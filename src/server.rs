use crate::{
    config::{Config, Credentials},
    files::{FilePolicy, roots},
    reply::Reply,
    security::SecurityPolicy,
    session::{MAX_SESSIONS, REQUEST_LIMIT, Session},
    wire::{self, Packet},
};
use anyhow::{Result, ensure};
use axum::{
    Router,
    body::to_bytes,
    extract::{
        Extension, Request, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, Uri},
    response::{IntoResponse, Response},
    routing::get,
};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use serde_json::json;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    task::JoinSet,
    time::{interval, timeout},
};
use tokio_util::sync::CancellationToken;

#[derive(serde::Deserialize)]
struct LoginRequest {
    #[serde(default)]
    secret: String,
    #[serde(default, rename = "protocolVersion")]
    protocol_version: i32,
}
#[derive(Clone)]
pub struct Connection {
    pub remote: std::net::IpAddr,
    pub scheme: &'static str,
}
pub struct App {
    pub config: Config,
    pub policy: SecurityPolicy,
    pub files: Arc<FilePolicy>,
    pub identity: crate::tls::Identity,
    pub storage: Arc<crate::storage_accounts::Storage>,
    socket_slots: Arc<tokio::sync::Semaphore>,
    credentials: Credentials,
    sessions: Mutex<HashMap<String, Arc<Session>>>,
}
impl App {
    pub fn new(mut config: Config, credentials: Credentials) -> Result<Arc<Self>> {
        let hosts = if_addrs::get_if_addrs()?
            .into_iter()
            .map(|i| i.ip().to_string())
            .collect::<Vec<_>>();
        let trusted = std::env::var("FOLDERSPAN_WEB_UI_ALLOWED_ORIGINS")
            .unwrap_or_else(|_| "*".into())
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect::<Vec<_>>();
        let policy = SecurityPolicy::new(hosts, trusted)?;
        config.data_dir = crate::config::canonical_path(&config.data_dir)?;
        let desktop = crate::instance_lock::desktop_data_dir()?;
        let desktop = crate::config::canonical_path(&desktop).unwrap_or(desktop);
        let private = vec![config.data_dir.clone(), desktop];
        let identity = crate::tls::Identity::load(&config.data_dir)?;
        let storage = crate::storage_accounts::Storage::load(&config.data_dir)?;
        Ok(Arc::new(Self {
            identity,
            storage,
            socket_slots: Arc::new(tokio::sync::Semaphore::new(256)),
            files: Arc::new(FilePolicy { private }),
            config,
            policy,
            credentials,
            sessions: Mutex::new(HashMap::new()),
        }))
    }
    fn create_session(&self) -> Result<Arc<Session>> {
        self.reap();
        let mut sessions = self.sessions.lock().unwrap();
        ensure!(sessions.len() < MAX_SESSIONS, "session capacity reached");
        let session = Session::new(&self.config.data_dir)?;
        session.own(session.cache.clone())?;
        sessions.insert(session.token.clone(), session.clone());
        Ok(session)
    }
    fn session(&self, token: &str, touch: bool) -> Option<Arc<Session>> {
        let mut sessions = self.sessions.lock().unwrap();
        let s = sessions.get(token)?.clone();
        if s.expired() {
            sessions.remove(token);
            s.close();
            return None;
        }
        if touch {
            s.touch();
        }
        Some(s)
    }
    pub fn release(&self, token: &str) {
        if let Some(s) = self.sessions.lock().unwrap().remove(token) {
            s.close();
        }
    }
    fn reap(&self) {
        self.sessions.lock().unwrap().retain(|_, s| {
            if s.expired() {
                s.close();
                false
            } else {
                true
            }
        });
    }
    pub async fn close(&self) {
        let sessions = self
            .sessions
            .lock()
            .unwrap()
            .drain()
            .map(|(_, s)| s)
            .collect::<Vec<_>>();
        for session in sessions {
            session.close_wait().await;
            let _ = timeout(
                Duration::from_secs(5),
                session.operations.acquire_many(REQUEST_LIMIT as u32),
            )
            .await;
        }
        self.storage.finish_cleanup().await;
    }
    pub async fn operation(
        &self,
        method: &str,
        path: &str,
        body: Vec<u8>,
        session: Arc<Session>,
        allows_credentials: bool,
    ) -> Reply {
        let Ok(permit) = session.operations.clone().try_acquire_owned() else {
            return Reply::error(429, "capacity", "management request capacity reached");
        };
        if path.split('?').next().is_some_and(|p| {
            p == "/api/web-ui/platform/compression"
                || p == "/api/web-ui/platform/compression/finish"
        }) {
            let _permit = permit;
            return tokio::select! {
                _=session.cancel.cancelled()=>Reply::error(401,"unauthorized","session expired"),
                r=crate::compression::handle(method,path,body,&session)=>r.unwrap_or_else(Reply::from_error),
            };
        }
        if path.starts_with("/api/web-ui/platform/http/") {
            let _permit = permit;
            return tokio::select! {
                _=session.cancel.cancelled()=>Reply::error(401,"unauthorized","session expired"),
                result=crate::outbound_http::handle(method,path,body,&session)=>result.unwrap_or_else(Reply::from_error),
            };
        }
        if path == "/api/web-ui/platform/networks"
            || path.starts_with("/api/web-ui/platform/networks/")
            || path.starts_with("/api/web-ui/platform/networks?")
        {
            let _permit = permit;
            return tokio::select! {
                _=session.cancel.cancelled()=>Reply::error(401,"unauthorized","session expired"),
                result=crate::networks::handle(Some(&self.storage),method,path,body,&session)=>result.unwrap_or_else(Reply::from_error),
            };
        }
        if path.starts_with("/api/web-ui/platform/storage/content/") {
            let _permit = permit;
            return tokio::select! {
                _=session.cancel.cancelled()=>Reply::error(401,"unauthorized","session expired"),
                result=crate::networks::content::handle(method,path,body,&session,&self.storage,
                    crate::networks::content::Host{cache_root:self.config.data_dir.join("content-transfers"),files:self.files.clone()},allows_credentials)=>result.unwrap_or_else(Reply::from_error),
            };
        }
        if path.starts_with("/api/web-ui/platform/storage/") {
            let _permit = permit;
            return tokio::select! {
                _=session.cancel.cancelled()=>Reply::error(401,"unauthorized","session expired"),
                result=crate::storage_accounts::handle(method,path,body,&session,&self.storage)=>result.unwrap_or_else(Reply::from_error),
            };
        }
        if let Some(path) = path.strip_prefix("/api/web-ui/platform/devices/official-signaling/") {
            if !cfg!(feature = "pro") {
                return Reply::error(404, "not_found", "official signaling is unavailable");
            }
            if !allows_credentials {
                return Reply::error(
                    403,
                    "forbidden",
                    "official signaling requires HTTPS or loopback",
                );
            }
            let (operation, query) = path.split_once('?').unwrap_or((path, ""));
            let _permit = permit;
            return tokio::select! {
                _ = session.cancel.cancelled() => Reply::error(401, "unauthorized", "session expired"),
                result = crate::official_signaling::handle(method, operation, query, &body, &session) => result.unwrap_or_else(Reply::from_error),
            };
        }
        if path.starts_with("/api/web-ui/platform/devices/") {
            let _permit = permit;
            return tokio::select! {
                _=session.cancel.cancelled()=>Reply::error(401,"unauthorized","session expired"),
                result=crate::devices::handle(method,path,body,&session,&self.identity,self.files.clone())=>result.unwrap_or_else(Reply::from_error),
            };
        }
        if method == "DELETE" && path.split('?').next() == Some("/api/web-ui/platform/resources") {
            let id = url::form_urlencoded::parse(
                path.split_once('?')
                    .map(|(_, q)| q)
                    .unwrap_or("")
                    .as_bytes(),
            )
            .find(|(name, _)| name == "handle")
            .map(|(_, value)| value.into_owned());
            if let Some(id) = id {
                session.release_wait(&id).await;
                return Reply::json(true);
            }
            return Reply::error(400, "invalid_argument", "invalid platform request");
        }
        if path == "/api/web-ui/platform/listeners"
            || path.starts_with("/api/web-ui/platform/listeners/")
            || path.starts_with("/api/web-ui/platform/listeners?")
        {
            let _permit = permit;
            return tokio::select! {
                _=session.cancel.cancelled()=>Reply::error(401,"unauthorized","session expired"),
                result=crate::listeners::handle(method,path,body,&session,&self.identity,self.files.clone())=>result.unwrap_or_else(Reply::from_error),
            };
        }
        let files = self.files.clone();
        let method = method.to_string();
        let path = path.to_string();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            files.handle(&method, &path, &body, &session)
        })
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("platform worker stopped")))
        .unwrap_or_else(Reply::from_error)
    }
    fn host_info(&self, s: &Session) -> serde_json::Value {
        let mut sensitive_paths: Vec<_> = self.files.private.iter().map(|p| {
            json!({"path":p,"sensitivity":"critical","category":"application_private_data","descendants":true})
        }).collect();
        // The browser selects the most specific rule. FilePolicy enforces the same session boundary.
        sensitive_paths
            .push(json!({"path":s.cache,"sensitivity":"none","category":"","descendants":true}));
        json!({"separator":std::path::MAIN_SEPARATOR_STR,"home":dirs::home_dir().unwrap_or_default(),
            "cache":s.cache,"app":std::env::current_dir().unwrap_or_default(),"roots":roots(),
            "interfaces":interfaces(),"fingerprint":self.identity.fingerprint,"publicKey":self.identity.public_key,"compressionCodecs":[0,1],
            "deviceCertificatePem":self.identity.certificate_pem,
            "officialSignalingGateway":if cfg!(feature = "pro"){crate::official_signaling::GATEWAY}else{""},
            "caseInsensitive":cfg!(any(windows,target_os="macos")),
            "sensitivePaths":sensitive_paths,
            "deviceId":self.identity.device_id,"deviceName":std::env::var("HOSTNAME").unwrap_or_else(|_|crate::config::DISPLAY_NAME.to_owned())})
    }
}
pub fn router(app: Arc<App>) -> Router {
    Router::new()
        .route("/api/web-ui/socket", get(socket_upgrade))
        .fallback(http)
        .with_state(app)
}
fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    if headers.get_all(name).iter().count() != 1 {
        return None;
    }
    headers.get(name)?.to_str().ok()
}
fn allows_credentials(connection: &Connection, headers: &HeaderMap) -> bool {
    if connection.scheme == "https" {
        return true;
    }
    if connection.scheme != "http" {
        return false;
    }
    let host = header(headers, "host").and_then(|h| h.parse::<axum::http::uri::Authority>().ok());
    let local_host = host.is_some_and(|h| {
        matches!(
            h.host()
                .trim_matches(['[', ']'])
                .to_ascii_lowercase()
                .as_str(),
            "localhost" | "127.0.0.1" | "::1" | "0:0:0:0:0:0:0:1"
        )
    });
    let local_peer = match connection.remote {
        std::net::IpAddr::V4(ip) => ip == std::net::Ipv4Addr::LOCALHOST,
        std::net::IpAddr::V6(ip) => {
            ip == std::net::Ipv6Addr::LOCALHOST
                || ip.to_ipv4_mapped() == Some(std::net::Ipv4Addr::LOCALHOST)
        }
    };
    local_host && local_peer
}
async fn socket_upgrade(
    State(app): State<Arc<App>>,
    Extension(c): Extension<Connection>,
    uri: Uri,
    headers: HeaderMap,
    ws: Result<WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>,
) -> Response {
    if uri != "/api/web-ui/socket"
        || !app.policy.allows(&headers, c.scheme, true)
        || header(&headers, "content-length").is_some_and(|s| s != "0")
    {
        return Reply::error(403, "forbidden", "request host or origin is not allowed")
            .into_response();
    }
    let Ok(permit) = app.socket_slots.clone().try_acquire_owned() else {
        return Reply::error(429, "capacity", "management connection capacity reached")
            .into_response();
    };
    match ws {
        Ok(ws) => ws
            .max_message_size(wire::WIRE_LIMIT)
            .max_frame_size(wire::WIRE_LIMIT)
            .write_buffer_size(0)
            .max_write_buffer_size(wire::WIRE_LIMIT * 2)
            .on_upgrade(move |ws| async move {
                let _permit = permit;
                socket(app, ws, allows_credentials(&c, &headers)).await
            }),
        Err(_) => Reply::error(403, "forbidden", "invalid WebSocket upgrade").into_response(),
    }
}
async fn http(
    State(app): State<Arc<App>>,
    Extension(c): Extension<Connection>,
    request: Request,
) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path();
    let management = path.starts_with("/api/web-ui/");
    if !app.policy.allows(&parts.headers, c.scheme, management) {
        return Reply::error(403, "forbidden", "request host or origin is not allowed")
            .into_response();
    }
    let method = parts.method.as_str();
    let result = if method == "OPTIONS" && management {
        let methods = ["GET", "POST", "PUT", "DELETE"];
        let allowed = [
            "content-type",
            "x-folderspan-webui-session",
            "x-folderspan-webui-version",
            "range",
        ];
        let requested = header(&parts.headers, "access-control-request-headers").unwrap_or("");
        if header(&parts.headers, "origin").is_none()
            || !header(&parts.headers, "access-control-request-method")
                .is_some_and(|v| methods.contains(&v))
            || parts
                .headers
                .get_all("access-control-request-headers")
                .iter()
                .count()
                > 1
            || requested
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .any(|s| !allowed.contains(&s.to_ascii_lowercase().as_str()))
        {
            Reply::error(
                403,
                "forbidden",
                "preflight method or headers are not allowed",
            )
        } else {
            let mut r = Reply::bytes(vec![]);
            r.status = 204;
            r.headers
                .insert("access-control-allow-methods".into(), methods.join(", "));
            r.headers
                .insert("access-control-allow-headers".into(), allowed.join(", "));
            r
        }
    } else if method == "GET" && path == "/api/web-ui/bootstrap" {
        Reply::json(
            json!({"mode":"attached","protocolVersion":wire::VERSION,"transport":"websocket"}),
        )
    } else if method == "POST" && path == "/api/web-ui/login" {
        match to_bytes(body, 16 * 1024)
            .await
            .ok()
            .and_then(|b| serde_json::from_slice::<LoginRequest>(&b).ok())
        {
            None => Reply::error(400, "invalid_argument", "invalid platform request"),
            Some(v) if v.protocol_version != wire::VERSION as i32 => Reply::error(
                426,
                "incompatible_protocol",
                "update Web and Runtime together",
            ),
            Some(v) if !app.credentials.matches(&v.secret) => {
                Reply::error(401, "unauthorized", "authentication failed")
            }
            Some(_) => match app.create_session() {
                Ok(s) => {
                    Reply::json(json!({"ok":true,"sessionToken":s.token,"host":app.host_info(&s)}))
                }
                Err(_) => Reply::error(429, "capacity", "session capacity reached"),
            },
        }
    } else if matches!(path, "/api/web-ui/session" | "/api/web-ui/files") {
        Reply::error(
            426,
            "incompatible_protocol",
            "WebSocket platform protocol v1 is required; update Web and Runtime together",
        )
    } else if management {
        if let Some(session) = header(&parts.headers, "x-folderspan-webui-session")
            .and_then(|t| app.session(t, path != "/api/web-ui/events"))
        {
            if header(&parts.headers, "x-folderspan-webui-version") != Some("1") {
                Reply::error(
                    426,
                    "incompatible_protocol",
                    "update Web and Runtime together",
                )
            } else if method == "POST" && path == "/api/web-ui/logout" {
                app.release(&session.token);
                Reply::json(true)
            } else if path == "/api/web-ui/events"
                || !wire::is_body_route(method, &parts.uri.to_string())
            {
                Reply::error(
                    426,
                    "incompatible_protocol",
                    "WebSocket platform command required",
                )
            } else {
                match to_bytes(body, wire::BODY_LIMIT).await {
                    Ok(body) => {
                        app.operation(
                            method,
                            &parts.uri.to_string(),
                            body.to_vec(),
                            session,
                            allows_credentials(&c, &parts.headers),
                        )
                        .await
                    }
                    Err(_) => Reply::error(400, "invalid_argument", "invalid platform request"),
                }
            }
        } else {
            Reply::error(401, "unauthorized", "session expired")
        }
    } else if matches!(method, "GET" | "HEAD") {
        return static_asset(
            &app.config.web_root,
            path,
            method == "HEAD",
            &app.files.private,
        )
        .await;
    } else {
        Reply::error(404, "not_found", "not found")
    };
    let mut r = result.into_response();
    if management {
        if let Some(origin) = parts.headers.get("origin") {
            r.headers_mut()
                .insert("access-control-allow-origin", origin.clone());
            r.headers_mut().insert("vary", "Origin".parse().unwrap());
            r.headers_mut().insert(
                "access-control-expose-headers",
                "Content-Range, Accept-Ranges, Content-Length, X-FolderSpan-End, X-FolderSpan-Size, X-FolderSpan-Device-Feedback-Timing, X-FolderSpan-Host-Time"
                    .parse()
                    .unwrap(),
            );
        }
    }
    r
}
async fn static_asset(
    root: &std::path::Path,
    path: &str,
    head: bool,
    private: &[PathBuf],
) -> Response {
    let not_found = || Reply::error(404, "not_found", "not found").into_response();
    let Ok(decoded) = percent_encoding::percent_decode_str(path).decode_utf8() else {
        return not_found();
    };
    let path = decoded.trim_start_matches('/');
    if path.contains(['\\', '\0']) || path.split('/').any(|s| matches!(s, "." | "..")) {
        return not_found();
    }
    let Ok(root) = root.canonicalize() else {
        return not_found();
    };
    let mut file = root.join(path);
    if file.is_dir() {
        file = file.join("index.html");
    }
    let Ok(file) = file.canonicalize() else {
        return not_found();
    };
    if !file.starts_with(&root) || !file.is_file() {
        return not_found();
    }
    let Ok(canonical) = crate::config::canonical_path(&file) else {
        return not_found();
    };
    if private
        .iter()
        .any(|root| crate::files::within(&canonical, root))
    {
        return not_found();
    }
    let Ok(stream) = tokio::fs::File::open(&file).await else {
        return not_found();
    };
    let Ok(metadata) = stream.metadata().await else {
        return not_found();
    };
    let body = if head {
        axum::body::Body::empty()
    } else {
        axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(stream))
    };
    axum::http::Response::builder()
        .status(200)
        .header("cache-control", "no-store")
        .header("x-content-type-options", "nosniff")
        .header("content-length", metadata.len())
        .header(
            "content-type",
            mime_guess::from_path(file).first_or_octet_stream().as_ref(),
        )
        .body(body)
        .expect("valid static response")
}
async fn receive(ws: &mut WebSocket) -> Result<Packet> {
    loop {
        match ws.recv().await {
            Some(Ok(Message::Binary(b))) => return Packet::decode(&b),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => anyhow::bail!("binary management message required"),
        }
    }
}
async fn send(ws: &mut WebSocket, p: Packet) -> Result<()> {
    timeout(
        crate::session::LEASE,
        ws.send(Message::Binary(p.encode()?.into())),
    )
    .await??;
    Ok(())
}
async fn socket(app: Arc<App>, mut ws: WebSocket, allows_credentials: bool) {
    let auth = timeout(Duration::from_secs(5), receive(&mut ws)).await;
    let Ok(Ok(auth)) = auth else { return };
    if auth.header.kind != "auth"
        || !auth.body.is_empty()
        || auth.header.version != wire::VERSION
        || !(1..=256).contains(&auth.header.token.len())
    {
        return;
    }
    let Some(session) = app.session(&auth.header.token, false) else {
        return;
    };
    if session.attach().is_err() {
        return;
    }
    let _ = serve_socket(&app, &session, &mut ws, allows_credentials).await;
    app.release(&session.token);
}
async fn serve_socket(
    app: &Arc<App>,
    s: &Arc<Session>,
    ws: &mut WebSocket,
    allows_credentials: bool,
) -> Result<()> {
    let mut ready = Packet::new("authenticated");
    ready.header.status = 200;
    send(ws, ready).await?;
    let mut jobs: JoinSet<(i64, Reply)> = JoinSet::new();
    let mut tasks: HashMap<i64, tokio::task::AbortHandle> = HashMap::new();
    let mut last_id = 0i64;
    let mut timer = interval(Duration::from_secs(20));
    timer.tick().await;
    let result=async {
        loop {
            tokio::select! {
                _=s.cancel.cancelled()=>break,
                _=timer.tick()=>{
                    ensure!(app.session(&s.token,false).is_some(),"session expired");
                    send(ws,Packet::new("heartbeat")).await?;
                    ws.send(Message::Ping(vec![].into())).await?;
                },
                event=s.next_event()=>{
                    let e=event?;
                    let mut p=Packet::new("event");p.header.id=e.id;p.header.handle=e.handle;p.header.event_type=e.kind;p.header.requires_reply=e.reply;p.body=e.body;send(ws,p).await?;
                },
                done=jobs.join_next(),if !jobs.is_empty()=>{
                    if let Some(Err(ref e))=done {
                        tasks.retain(|_,handle|handle.id()!=e.id());
                    }
                    if let Some(Ok((id,response)))=done {
                        let mut p=Packet::new("response");p.header.id=id;p.header.status=response.status;p.header.headers=response.headers;p.body=response.body;
                        send(ws,p).await?;tasks.remove(&id);
                    }
                },
                packet=receive(ws)=>{
                    let packet=packet?;ensure!(app.session(&s.token,false).is_some(),"session expired");
                    let h=packet.header;
                    match h.kind.as_str() {
                        "heartbeat"=>s.heartbeat(),
                        "reply"|"reply-failed"=>s.reply(h.id,packet.body,h.kind=="reply-failed")?,
                        "cancel"=>{if let Some(task)=tasks.get(&h.id){task.abort();}},
                        "request"=>{
                            ensure!(h.id>last_id,"management request id invalid");last_id=h.id;
                            if tasks.len()>=REQUEST_LIMIT {
                                let mut p=Packet::new("response");p.header.id=h.id;p.header.status=429;
                                p.body=serde_json::to_vec(&json!({"code":"capacity","error":"management request capacity reached"}))?;send(ws,p).await?;continue;
                            }
                            ensure!(matches!(h.method.as_str(),"GET"|"POST"|"PUT"|"DELETE")&&wire::is_command_route(&h.method,&h.path),"invalid command route");
                            let app=app.clone();let s=s.clone();let id=h.id;s.touch();
                            let task=jobs.spawn(async move{let response=app.operation(&h.method,&h.path,packet.body,s,allows_credentials).await;(id,response)});
                            tasks.insert(id,task);
                        },
                        _=>anyhow::bail!("unexpected management message"),
                    }
                }
            }
        }
        Ok(())
    }.await;
    jobs.abort_all();
    while jobs.join_next().await.is_some() {}
    result
}
pub async fn serve(listener: TcpListener, app: Arc<App>, cancel: CancellationToken) -> Result<()> {
    let tls = tokio_rustls::TlsAcceptor::from(app.identity.server.clone());
    let router = router(app.clone());
    let slots = Arc::new(tokio::sync::Semaphore::new(256));
    let mut jobs = JoinSet::new();
    let mut reaper = interval(Duration::from_secs(5));
    loop {
        tokio::select! {
            _=cancel.cancelled()=>break,
            _=reaper.tick()=>app.reap(),
            _=jobs.join_next(),if !jobs.is_empty()=>{},
            accepted=listener.accept()=>{
                let (stream,peer)=accepted?;
                let Ok(permit)=slots.clone().try_acquire_owned()else{drop(stream);continue;};
                let tls=tls.clone();let router=router.clone();
                jobs.spawn(async move {
                    let _permit=permit;
                    let mut byte=[0;1];if !matches!(timeout(Duration::from_secs(5),stream.peek(&mut byte)).await,Ok(Ok(1))){return;}
                    let https=byte[0]==22;
                    if https {
                        if let Ok(Ok(stream))=timeout(Duration::from_secs(5),tls.accept(stream)).await {
                            let service=TowerToHyperService::new(router.layer(Extension(Connection{scheme:"https",remote:peer.ip()})));
                            let _=hyper::server::conn::http1::Builder::new().timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(Duration::from_secs(10)).max_headers(64).serve_connection(TokioIo::new(stream),service).with_upgrades().await;
                        }
                    }else{
                        let service=TowerToHyperService::new(router.layer(Extension(Connection{scheme:"http",remote:peer.ip()})));
                        let _=hyper::server::conn::http1::Builder::new().timer(hyper_util::rt::TokioTimer::new()).header_read_timeout(Duration::from_secs(10)).max_headers(64).serve_connection(TokioIo::new(stream),service).with_upgrades().await;
                    }
                });
            }
        }
    }
    app.close().await;
    jobs.abort_all();
    while jobs.join_next().await.is_some() {}
    Ok(())
}

pub fn interfaces() -> serde_json::Value {
    let mut grouped: std::collections::BTreeMap<String, Vec<serde_json::Value>> =
        std::collections::BTreeMap::new();
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        grouped.entry(i.name.clone()).or_default().push(
            json!({"address":i.ip().to_string(),"isIPv6":i.ip().is_ipv6(),"prefixLength":null}),
        );
    }
    json!(grouped.into_iter().map(|(name,addresses)|json!({"name":name,"displayName":name,"isUp":true,
        "isLoopback":addresses.iter().all(|a|a["address"].as_str().and_then(|s|s.parse::<std::net::IpAddr>().ok()).is_some_and(|ip|ip.is_loopback())),"addresses":addresses})).collect::<Vec<_>>())
}

#[cfg(test)]
mod content_origin_tests {
    use super::*;
    #[test]
    fn content_passwords_require_real_tls_or_exact_local_host_and_peer() {
        fn allowed(scheme: &'static str, host: &str, peer: &str) -> bool {
            let mut headers = HeaderMap::new();
            headers.insert("host", host.parse().unwrap());
            // Forwarding claims do not alter the listener's transport evidence.
            headers.insert("x-forwarded-proto", "https".parse().unwrap());
            headers.insert("x-forwarded-for", "127.0.0.1".parse().unwrap());
            allows_credentials(
                &Connection {
                    scheme,
                    remote: peer.parse().unwrap(),
                },
                &headers,
            )
        }
        for host in [
            "localhost:12043",
            "LOCALHOST:12043",
            "127.0.0.1:12043",
            "[::1]:12043",
            "[0:0:0:0:0:0:0:1]:12043",
        ] {
            for peer in ["127.0.0.1", "::1", "::ffff:127.0.0.1"] {
                assert!(allowed("http", host, peer));
            }
            for peer in ["192.0.2.1", "127.0.0.2", "::ffff:127.0.0.2"] {
                assert!(!allowed("http", host, peer));
            }
        }
        for host in [
            "example.test",
            "127.0.0.2",
            "localhost.example.test",
            "[::ffff:127.0.0.1]",
        ] {
            assert!(!allowed("http", host, "127.0.0.1"));
            assert!(allowed("https", host, "192.0.2.1"));
        }
        assert!(!allowed("ws", "localhost", "127.0.0.1"));
        let connection = Connection {
            scheme: "http",
            remote: "127.0.0.1".parse().unwrap(),
        };
        let mut headers = HeaderMap::new();
        assert!(!allows_credentials(&connection, &headers));
        headers.append("host", "localhost".parse().unwrap());
        headers.append("host", "localhost".parse().unwrap());
        assert!(!allows_credentials(&connection, &headers));
    }
}

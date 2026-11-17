use folderspan_headless_rust::{
    devices,
    files::FilePolicy,
    listeners,
    reply::Reply,
    session::{Event, Session},
    tls::Identity,
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    net::{TcpListener, TcpStream},
};
struct Host {
    root: tempfile::TempDir,
    session: Arc<Session>,
    identity: Identity,
    files: Arc<FilePolicy>,
}
impl Host {
    fn new() -> Self {
        let root = tempfile::tempdir_in(
            folderspan_headless_rust::config::canonical_path(&std::env::temp_dir()).unwrap(),
        )
        .unwrap();
        let private = root.path().join("private");
        std::fs::create_dir(&private).unwrap();
        let session = Session::new(&private).unwrap();
        let identity = Identity::load(&private).unwrap();
        Self {
            root,
            session,
            identity,
            files: Arc::new(FilePolicy {
                private: vec![private],
            }),
        }
    }
    async fn call(&self, method: &str, path: &str, body: Vec<u8>) -> anyhow::Result<Reply> {
        listeners::handle(
            method,
            &format!("/api/web-ui/platform/listeners{path}"),
            body,
            &self.session,
            &self.identity,
            self.files.clone(),
        )
        .await
    }
    async fn open(&self, kind: &str, port: u16, lan: bool) -> String {
        let r = self
            .call(
                "POST",
                "",
                serde_json::to_vec(
                    &json!({"kind":kind,"port":port,"lanAccess":lan,"callbackId":"browser"}),
                )
                .unwrap(),
            )
            .await
            .unwrap();
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(v["httpsPort"], port);
        v["handle"].as_str().unwrap().into()
    }
    async fn event(&self) -> Event {
        tokio::time::timeout(Duration::from_secs(5), self.session.next_event())
            .await
            .unwrap()
            .unwrap()
    }
    async fn request(&self) -> (i64, String, Value) {
        let event = self.event().await;
        assert_eq!(event.kind, "http-request");
        assert_eq!(event.handle, "browser");
        assert!(event.reply);
        let id = String::from_utf8(event.body).unwrap();
        assert_eq!(id.len(), 32);
        let meta = self
            .call("GET", &format!("/requests?handle={id}"), vec![])
            .await
            .unwrap();
        (event.id, id, serde_json::from_slice(&meta.body).unwrap())
    }
    fn reply(&self, event: i64, value: Value) {
        self.session
            .reply(event, serde_json::to_vec(&value).unwrap(), false)
            .unwrap();
    }
    async fn read(&self, id: &str) -> Vec<u8> {
        let mut all = vec![];
        loop {
            let r = self
                .call("GET", &format!("/body?handle={id}&length=32768"), vec![])
                .await
                .unwrap();
            assert!(r.body.len() <= 32768);
            all.extend(r.body);
            if r.headers["x-folderspan-end"] == "true" {
                return all;
            }
        }
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.session.close();
    }
}
fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .danger_accept_invalid_certs(true)
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap()
}
async fn port(device: bool) -> u16 {
    loop {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p = l.local_addr().unwrap().port();
        if !device || p < 65534 && TcpListener::bind(("127.0.0.1", p + 2)).await.is_ok() {
            return p;
        }
    }
}
#[tokio::test]
async fn share_relays_http_https_raw_callback_and_bounded_bodies() {
    let h = Host::new();
    let p = port(false).await;
    let listener = h.open("link-share", p, true).await;
    let upload = vec![173; 2 * 1024 * 1024 + 19];
    let download = vec![92; 2 * 1024 * 1024 + 31];
    let c = client();
    let bytes = upload.clone();
    let task = tokio::spawn(async move {
        let response = c
            .put(format!("http://127.0.0.1:{p}/api/share/upload?name=a%20b"))
            .header("X-Probe", "value")
            .body(bytes)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let cookies = response.headers().get_all("set-cookie").iter().count();
        (status.as_u16(), cookies, response.bytes().await.unwrap())
    });
    let (event, id, meta) = h.request().await;
    assert_eq!(meta["method"], "PUT");
    assert_eq!(meta["scheme"], "http");
    assert_eq!(meta["uri"], "/api/share/upload?name=a%20b");
    assert_eq!(meta["headers"]["x-probe"][0], "value");
    assert_eq!(meta["contentLength"], upload.len());
    assert_eq!(h.read(&id).await, upload);
    h.reply(event, json!({"status":201,"headers":[{"first":"Set-Cookie","second":"a=1"},{"first":"Set-Cookie","second":"b=2"}],"contentLength":null}));
    for bytes in download.chunks(65536) {
        h.call("PUT", &format!("/body?handle={id}"), bytes.to_vec())
            .await
            .unwrap();
    }
    h.call("POST", &format!("/body?handle={id}"), vec![])
        .await
        .unwrap();
    let (status, cookies, body) = task.await.unwrap();
    assert_eq!(status, 201);
    assert_eq!(cookies, 2);
    assert_eq!(body.as_ref(), download.as_slice());
    let c = client();
    let request = tokio::spawn(async move {
        c.get(format!("https://127.0.0.1:{p}/status"))
            .send()
            .await
            .unwrap()
            .status()
    });
    let (event, _, meta) = h.request().await;
    assert_eq!(meta["scheme"], "https");
    h.reply(event, json!({"status":204,"headers":[],"contentLength":0}));
    assert_eq!(request.await.unwrap(), 204);
    h.session.release_wait(&listener).await;
    let rebound = listeners::bind_public(p).unwrap();
    drop(rebound);
}
#[tokio::test]
async fn host_file_ranges_enforce_private_paths_and_symlink_boundaries() {
    let h = Host::new();
    let p = port(false).await;
    h.open("link-share", p, true).await;
    let data = (0..400000).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    let file = h.root.path().join("测试 .bin");
    std::fs::write(&file, &data).unwrap();
    let private = h.root.path().join("private/secret");
    std::fs::write(&private, b"secret").unwrap();
    let mut paths = vec![(file.clone(), 206)];
    paths.push((private, 500));
    #[cfg(unix)]
    {
        let link = h.root.path().join("link");
        std::os::unix::fs::symlink(&file, &link).unwrap();
        paths.push((link, 500));
    }
    for (path, expected) in paths {
        let c = client();
        let request = tokio::spawn(async move {
            let r = c
                .get(format!("http://127.0.0.1:{p}/file"))
                .send()
                .await
                .unwrap();
            (r.status().as_u16(), r.bytes().await.unwrap())
        });
        let (event, _, _) = h.request().await;
        h.reply(event, json!({"status":206,"headers":[],"contentLength":65537,"hostFileRange":{"path":path,"offset":7,"length":65537}}));
        let (status, body) = request.await.unwrap();
        assert_eq!(status, expected);
        if status == 206 {
            assert_eq!(body.as_ref(), &data[7..65544]);
        } else {
            assert!(!String::from_utf8_lossy(&body).contains("secret"));
        }
    }
}
#[tokio::test]
async fn mcp_is_loopback_only_and_rejects_excess_or_get_body_before_approval() {
    let h = Host::new();
    let p = port(false).await;
    h.open("mcp", p, false).await;
    let c = client();
    for (method, size) in [
        (reqwest::Method::POST, 1024 * 1024 + 1),
        (reqwest::Method::GET, 1),
    ] {
        let r = c
            .request(method, format!("http://127.0.0.1:{p}/mcp"))
            .body(vec![0; size])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 413);
    }
    assert!(h.session.receiver.lock().await.try_recv().is_err());
    if let Some(ip) = if_addrs::get_if_addrs().unwrap().into_iter().find_map(|i| {
        if let if_addrs::IfAddr::V4(v) = i.addr {
            (!v.ip.is_loopback()).then_some(v.ip)
        } else {
            None
        }
    }) {
        assert!(c.get(format!("http://{ip}:{p}/mcp")).send().await.is_err());
    }
    let request = tokio::spawn(async move {
        c.post(format!("http://127.0.0.1:{p}/mcp"))
            .body(vec![8; 1024 * 1024])
            .send()
            .await
            .unwrap()
            .status()
    });
    let (event, id, _) = h.request().await;
    assert_eq!(h.read(&id).await.len(), 1024 * 1024);
    h.reply(event, json!({"status":204,"headers":[],"contentLength":0}));
    assert_eq!(request.await.unwrap(), 204);
}
#[tokio::test]
async fn device_alpn_fingerprint_channels_approval_and_signatures() {
    let h = Host::new();
    let p = port(true).await;
    let listener = h.open("device", p, true).await;
    let connected = devices::handle(
        "POST",
        "/api/web-ui/platform/devices/connect",
        serde_json::to_vec(
            &json!({"host":"127.0.0.1","port":p,"fingerprint":h.identity.fingerprint}),
        )
        .unwrap(),
        &h.session,
        &h.identity,
        h.files.clone(),
    )
    .await
    .unwrap();
    let connected: Value = serde_json::from_slice(&connected.body).unwrap();
    assert_eq!(connected["fingerprint"], h.identity.fingerprint);
    let client_id = connected["handle"].as_str().unwrap();
    let event = h.event().await;
    assert_eq!(event.kind, "device-accepted");
    let accepted: Value = serde_json::from_slice(&event.body).unwrap();
    let server_id = accepted["handle"].as_str().unwrap();
    let write = |id: &str| format!("/api/web-ui/platform/devices/channel?handle={id}&length=1024");
    let payload = vec![0, 128, 255, 1, 2];
    devices::handle(
        "PUT",
        &write(client_id),
        payload.clone(),
        &h.session,
        &h.identity,
        h.files.clone(),
    )
    .await
    .unwrap();
    assert_eq!(
        devices::handle(
            "GET",
            &write(server_id),
            vec![],
            &h.session,
            &h.identity,
            h.files.clone()
        )
        .await
        .unwrap()
        .body,
        payload
    );
    let sign = devices::handle(
        "POST",
        "/api/web-ui/platform/devices/sign",
        payload.clone(),
        &h.session,
        &h.identity,
        h.files.clone(),
    )
    .await
    .unwrap();
    let signature: String = serde_json::from_slice(&sign.body).unwrap();
    let result = devices::handle("POST","/api/web-ui/platform/devices/verify",serde_json::to_vec(&json!({"publicKey":h.identity.public_key,"payload":[0,-128,-1,1,2],"signature":signature})).unwrap(),&h.session,&h.identity,h.files.clone()).await.unwrap();
    assert_eq!(result.body, b"true");
    assert!(
        client()
            .get(format!("https://127.0.0.1:{p}/not-http"))
            .send()
            .await
            .is_err()
    );
    let c = client();
    let approval = p + 2;
    assert_eq!(
        c.post(format!("https://127.0.0.1:{approval}/approve"))
            .body(vec![1; 65537])
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    let request = tokio::spawn(async move {
        c.post(format!("https://127.0.0.1:{approval}/approve"))
            .body("approve")
            .send()
            .await
            .unwrap()
            .status()
    });
    let (event, id, meta) = h.request().await;
    assert_eq!(meta["port"], approval);
    assert_eq!(h.read(&id).await, b"approve");
    h.reply(event, json!({"status":204,"headers":[],"contentLength":0}));
    assert_eq!(request.await.unwrap(), 204);
    let s = h.session.clone();
    let identity = Identity::load(&h.root.path().join("private")).unwrap();
    let path = write(server_id);
    let files = h.files.clone();
    let pending =
        tokio::spawn(
            async move { devices::handle("GET", &path, vec![], &s, &identity, files).await },
        );
    tokio::task::yield_now().await;
    h.session.release_wait(server_id).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    h.session.release_wait(client_id).await;
    h.session.release_wait(&listener).await;
    drop(listeners::bind_public(p).unwrap());
    drop(listeners::bind_public(approval).unwrap());
}
#[tokio::test]
async fn disconnects_during_reverse_approval_do_not_exhaust_callbacks() {
    let h = Host::new();
    let p = port(false).await;
    h.open("link-share", p, true).await;
    for _ in 0..40 {
        let mut connection = TcpStream::connect(("127.0.0.1", p)).await.unwrap();
        connection
            .write_all(b"GET /pending HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let (event, id, _) = h.request().await;
        drop(connection);
        let mut removed = false;
        for _ in 0..100 {
            if h.call("GET", &format!("/requests?handle={id}"), vec![])
                .await
                .is_err()
            {
                removed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        assert!(removed, "peer disconnect left a pending incoming handle");
        assert!(h.session.reply(event, vec![], false).is_err());
    }
    assert!(!h.session.cancel.is_cancelled());
}
#[tokio::test]
async fn rejected_listener_ownership_releases_bound_ports() {
    let h = Host::new();
    for _ in 0..64 {
        h.session.own(0u32).unwrap();
    }
    let p = port(true).await;
    let r = h
        .call(
            "POST",
            "",
            serde_json::to_vec(&json!({"kind":"device","port":p,"callbackId":"x"})).unwrap(),
        )
        .await;
    assert!(r.is_err());
    drop(listeners::bind_public(p).unwrap());
    drop(listeners::bind_public(p + 2).unwrap());
}
#[tokio::test]
async fn udp_events_use_signed_bytes_and_close_releases_socket() {
    let h = Host::new();
    let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let p = socket.local_addr().unwrap().port();
    drop(socket);
    let r = devices::handle(
        "POST",
        "/api/web-ui/platform/devices/udp/listen",
        serde_json::to_vec(&json!({"callbackId":"udp","port":p})).unwrap(),
        &h.session,
        &h.identity,
        h.files.clone(),
    )
    .await
    .unwrap();
    let id: Value = serde_json::from_slice(&r.body).unwrap();
    let sender = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
    sender
        .send_to(&[0, 128, 255], ("127.0.0.1", p))
        .await
        .unwrap();
    let event = h.event().await;
    assert_eq!(event.kind, "udp-packet");
    let packet: Value = serde_json::from_slice(&event.body).unwrap();
    assert_eq!(packet["host"], "127.0.0.1");
    assert_eq!(packet["payload"], json!([0, -128, -1]));
    h.session.release_wait(id["id"].as_str().unwrap()).await;
    drop(tokio::net::UdpSocket::bind(("0.0.0.0", p)).await.unwrap());
}

impl Host {
    async fn device(
        &self,
        method: &str,
        id: &str,
        operation: &str,
        body: Vec<u8>,
    ) -> anyhow::Result<Reply> {
        devices::handle(
            method,
            &format!("/api/web-ui/platform/devices/transport?handle={id}{operation}"),
            body,
            &self.session,
            &self.identity,
            self.files.clone(),
        )
        .await
    }
    async fn control(&self, id: &str, value: Value) -> anyhow::Result<Value> {
        let r = self
            .device(
                "POST",
                id,
                "&operation=control",
                serde_json::to_vec(&value)?,
            )
            .await?;
        Ok(serde_json::from_slice(&r.body)?)
    }
    async fn framed_pair(&self) -> (String, String) {
        let p = port(true).await;
        self.open("device", p, true).await;
        let r = devices::handle(
            "POST",
            "/api/web-ui/platform/devices/connect",
            serde_json::to_vec(&json!({"host":"127.0.0.1","port":p})).unwrap(),
            &self.session,
            &self.identity,
            self.files.clone(),
        )
        .await
        .unwrap();
        let v: Value = serde_json::from_slice(&r.body).unwrap();
        let client = v["handle"].as_str().unwrap().to_owned();
        let event = self.event().await;
        assert_eq!(event.kind, "device-accepted");
        let v: Value = serde_json::from_slice(&event.body).unwrap();
        let server = v["handle"].as_str().unwrap().to_owned();
        for (id, is_client) in [(&client, true), (&server, false)] {
            let plan =
                json!({"sessionWindowBytes":131072,"streamWindowBytes":65536,"maxFileStreams":2});
            let r = self
                .device(
                    "POST",
                    id,
                    "",
                    serde_json::to_vec(
                        &json!({"sendPlan":plan,"receivePlan":plan,"isClient":is_client}),
                    )
                    .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.headers["x-folderspan-device-feedback-timing"], "1");
        }
        (client, server)
    }
    async fn frame(&self, handle: &str, kind: u8) -> folderspan_headless_rust::transport::Frame {
        let event = self.event().await;
        assert_eq!(event.handle, handle);
        assert_eq!(event.kind, "device-frames");
        let frame = folderspan_headless_rust::transport::Frame::decode(&event.body).unwrap();
        assert_eq!(frame.kind, kind);
        frame
    }
}
#[tokio::test]
async fn framed_stream_ids_credit_body_channel_control_and_ping() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    assert!(
        tokio::time::timeout(
            Duration::from_secs(1),
            devices::handle(
                "GET",
                &format!("/api/web-ui/platform/devices/channel?handle={client}&length=1"),
                vec![],
                &h.session,
                &h.identity,
                h.files.clone()
            )
        )
        .await
        .unwrap()
        .is_err()
    );
    let allocated = h
        .control(
            &client,
            json!({"operation":"allocate","payload":[1,-128,-1]}),
        )
        .await
        .unwrap();
    assert_eq!(allocated["streamId"], 1);
    assert!(h.session.receiver.lock().await.try_recv().is_err());
    h.control(&client, json!({"operation":"start","streamId":1}))
        .await
        .unwrap();
    let open = h.frame(&server, 2).await;
    assert_eq!(open.stream, 1);
    assert_eq!(open.body, vec![1, 128, 255]);
    assert!(
        h.control(&client, json!({"operation":"start","streamId":1}))
            .await
            .is_err()
    );
    let allocate = h
        .control(&server, json!({"operation":"allocate"}))
        .await
        .unwrap();
    assert_eq!(allocate["streamId"], 2);
    h.control(&server, json!({"operation":"start","streamId":2}))
        .await
        .unwrap();
    h.frame(&client, 2).await;
    let payload = vec![203; 65536];
    h.device(
        "POST",
        &client,
        "&operation=data&streamId=1",
        payload.clone(),
    )
    .await
    .unwrap();
    let frame = h.frame(&server, 3).await;
    assert!(frame.body.is_empty());
    assert_eq!(
        h.device("GET", &server, "&operation=body&streamId=1", vec![])
            .await
            .unwrap()
            .body,
        payload
    );
    let s = h.session.clone();
    let id = client.clone();
    let blocked = tokio::spawn(async move {
        folderspan_headless_rust::transport::handle(
            "POST",
            &format!(
                "/api/web-ui/platform/devices/transport?handle={id}&operation=data&streamId=1"
            ),
            vec![9; 65536],
            &s,
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(!blocked.is_finished(), "stream sent past exhausted credit");
    h.control(
        &server,
        json!({"operation":"window","streamId":1,"value":65536}),
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), blocked)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    h.frame(&server, 3).await;
    assert_eq!(
        h.device("GET", &server, "&operation=body&streamId=1", vec![])
            .await
            .unwrap()
            .body,
        vec![9; 65536]
    );
    h.control(
        &client,
        json!({"operation":"control-frame","payload":[0,-128,-1]}),
    )
    .await
    .unwrap();
    let frame = h.frame(&server, 3).await;
    assert_eq!(frame.stream, 0);
    assert_eq!(frame.body, vec![0, 128, 255]);
    let s = h.session.clone();
    let id = client.clone();
    let ping = tokio::spawn(async move {
        folderspan_headless_rust::transport::handle(
            "POST",
            &format!("/api/web-ui/platform/devices/transport?handle={id}&operation=control"),
            serde_json::to_vec(&json!({"operation":"ping","payload":[7,-1]})).unwrap(),
            &s,
        )
        .await
    });
    assert_eq!(h.frame(&server, 6).await.body, vec![7, 255]);
    let response = tokio::time::timeout(Duration::from_secs(2), ping)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&response.body).unwrap()["payload"],
        json!([7, -1])
    );
    h.control(
        &server,
        json!({"operation":"trailer","streamId":1,"payload":[1]}),
    )
    .await
    .unwrap();
    h.frame(&client, 4).await;
    assert!(
        h.device("POST", &client, "&operation=data&streamId=1", vec![1])
            .await
            .is_err()
    );
}
#[tokio::test]
async fn bad_frame_header_closes_without_waiting_for_declared_payload() {
    let h = Host::new();
    let p = port(true).await;
    h.open("device", p, true).await;
    let r = devices::handle(
        "POST",
        "/api/web-ui/platform/devices/connect",
        serde_json::to_vec(&json!({"host":"127.0.0.1","port":p})).unwrap(),
        &h.session,
        &h.identity,
        h.files.clone(),
    )
    .await
    .unwrap();
    let v: Value = serde_json::from_slice(&r.body).unwrap();
    let client = v["handle"].as_str().unwrap();
    let e = h.event().await;
    let v: Value = serde_json::from_slice(&e.body).unwrap();
    let server = v["handle"].as_str().unwrap();
    let plan = json!({"sessionWindowBytes":65536,"streamWindowBytes":65536,"maxFileStreams":1});
    h.device(
        "POST",
        server,
        "",
        serde_json::to_vec(&json!({"sendPlan":plan,"receivePlan":plan,"isClient":false})).unwrap(),
    )
    .await
    .unwrap();
    let mut bad = vec![3];
    bad.extend(1i32.to_le_bytes());
    bad.extend(65537i32.to_le_bytes());
    devices::handle(
        "PUT",
        &format!("/api/web-ui/platform/devices/channel?handle={client}"),
        bad,
        &h.session,
        &h.identity,
        h.files.clone(),
    )
    .await
    .unwrap();
    let event = h.event().await;
    assert_eq!(event.kind, "device-end");
    assert_eq!(event.handle, server);
}
#[tokio::test]
async fn reset_and_release_wake_credit_waiters_and_stream_limits_are_bounded() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    for i in 0..256 {
        let v = h
            .control(&client, json!({"operation":"allocate"}))
            .await
            .unwrap();
        assert_eq!(v["streamId"], i * 2 + 1);
    }
    assert!(
        h.control(&client, json!({"operation":"allocate"}))
            .await
            .is_err()
    );
    h.control(&client, json!({"operation":"reset","streamId":1}))
        .await
        .unwrap();
    h.frame(&server, 5).await;
    assert_eq!(
        h.control(&client, json!({"operation":"allocate"}))
            .await
            .unwrap()["streamId"],
        513
    );
    h.control(&client, json!({"operation":"start","streamId":3}))
        .await
        .unwrap();
    h.frame(&server, 2).await;
    h.device(
        "POST",
        &client,
        "&operation=data&streamId=3",
        vec![8; 65536],
    )
    .await
    .unwrap();
    h.frame(&server, 3).await;
    h.device("GET", &server, "&operation=body&streamId=3", vec![])
        .await
        .unwrap();
    let s = h.session.clone();
    let id = client.clone();
    let blocked = tokio::spawn(async move {
        folderspan_headless_rust::transport::handle(
            "POST",
            &format!(
                "/api/web-ui/platform/devices/transport?handle={id}&operation=data&streamId=3"
            ),
            vec![9],
            &s,
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!blocked.is_finished());
    h.session.release_wait(&client).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(2), blocked)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
}

impl Host {
    async fn transfer(&self, id: &str, value: Value) -> anyhow::Result<String> {
        let r = self
            .device(
                "POST",
                id,
                "&operation=transfer",
                serde_json::to_vec(&value)?,
            )
            .await?;
        Ok(serde_json::from_slice::<Value>(&r.body)?["id"]
            .as_str()
            .unwrap()
            .into())
    }
    async fn transfer_status(&self, id: &str, method: &str, pause: bool) -> Value {
        let r = devices::handle(
            method,
            &format!("/api/web-ui/platform/devices/transfers?handle={id}&pause={pause}"),
            vec![],
            &self.session,
            &self.identity,
            self.files.clone(),
        )
        .await
        .unwrap();
        serde_json::from_slice(&r.body).unwrap()
    }
    async fn complete(&self, id: &str) -> Value {
        for _ in 0..500 {
            let status = self.transfer_status(id, "GET", false).await;
            if status["complete"] == true {
                return status;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("device transfer did not complete");
    }
    async fn write_stream(&self, client: &str, server: &str) -> i32 {
        let stream = self
            .control(
                client,
                json!({"operation":"allocate","payload":[10,5,87,114,105,116,101]}),
            )
            .await
            .unwrap()["streamId"]
            .as_i64()
            .unwrap() as i32;
        self.control(client, json!({"operation":"start","streamId":stream}))
            .await
            .unwrap();
        assert_eq!(self.frame(server, 2).await.stream, stream);
        stream
    }
}
#[tokio::test]
async fn host_file_transfer_auto_starts_open_obeys_pause_and_commits_after_trailer() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    let source = h.root.path().join("source.bin");
    let target = h.root.path().join("new/nested/接收 .bin");
    let bytes = (0..2 * 1024 * 1024 + 17)
        .map(|n| (n % 251) as u8)
        .collect::<Vec<_>>();
    std::fs::write(&source, &bytes).unwrap();
    let stream = h
        .control(
            &client,
            json!({"operation":"allocate","payload":[10,5,87,114,105,116,101]}),
        )
        .await
        .unwrap()["streamId"]
        .as_i64()
        .unwrap();
    let sender=h.transfer(&client,json!({"kind":"SendFile","streamId":stream,"path":source,"fileSize":bytes.len(),"endOffset":bytes.len()})).await.unwrap();
    h.frame(&server, 2).await;
    let receiver=h.transfer(&server,json!({"kind":"ReceiveFile","streamId":stream,"path":target,"fileSize":bytes.len(),"endOffset":bytes.len(),"initiallyPaused":true,"progressCallbackId":"progress"})).await.unwrap();
    h.control(&client, json!({"operation":"start","streamId":stream}))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(
        h.transfer_status(&receiver, "GET", false).await["complete"],
        false
    );
    assert_eq!(
        h.transfer_status(&sender, "GET", false).await["complete"],
        false
    );
    h.transfer_status(&receiver, "POST", false).await;
    let sent = h.complete(&sender).await;
    assert_eq!(sent["error"], "");
    assert_eq!(sent["result"]["committedFileBytes"], bytes.len());
    assert_eq!(
        h.transfer_status(&receiver, "GET", false).await["complete"],
        false,
        "receive committed without terminal frame"
    );
    h.control(&client, json!({"operation":"trailer","streamId":stream}))
        .await
        .unwrap();
    let received = h.complete(&receiver).await;
    assert_eq!(received["error"], "");
    assert_eq!(received["result"]["committedFileBytes"], bytes.len());
    assert_eq!(std::fs::read(&target).unwrap(), bytes);
    // Completion is ordered ahead of conflated progress updates.
    let mut complete = false;
    for _ in 0..4 {
        let event = h.event().await;
        if event.kind == "device-progress"
            && serde_json::from_slice::<Value>(&event.body).unwrap()["complete"] == true
        {
            complete = true;
            break;
        }
    }
    assert!(complete);
    h.session.release_wait(&sender).await;
    h.session.release_wait(&receiver).await;
}
#[tokio::test]
async fn incomplete_host_receive_removes_only_new_targets_and_keeps_existing_evidence() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    for existing in [false, true] {
        let target = h
            .root
            .path()
            .join(if existing { "existing" } else { "new" });
        if existing {
            std::fs::write(&target, vec![77; 100]).unwrap();
        }
        let stream = h.write_stream(&client, &server).await;
        let receiver=h.transfer(&server,json!({"kind":"ReceiveFile","streamId":stream,"path":target,"fileSize":100,"endOffset":100})).await.unwrap();
        h.device(
            "POST",
            &client,
            &format!("&operation=data&streamId={stream}"),
            b"abc".to_vec(),
        )
        .await
        .unwrap();
        for _ in 0..200 {
            if target.exists() && std::fs::read(&target).unwrap().starts_with(b"abc") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        h.control(&client, json!({"operation":"reset","streamId":stream}))
            .await
            .unwrap();
        let status = h.complete(&receiver).await;
        assert!(!status["error"].as_str().unwrap().is_empty());
        h.session.release_wait(&receiver).await;
        if existing {
            let data = std::fs::read(&target).unwrap();
            assert_eq!(&data[..3], b"abc");
            assert_eq!(&data[3..], &vec![77; 97]);
        } else {
            assert!(!target.exists(), "incomplete new file was retained");
        }
        for _ in 0..2 {
            let event = h.event().await;
            assert_eq!(event.kind, "device-frames");
            assert_eq!(
                folderspan_headless_rust::transport::Frame::decode(&event.body)
                    .unwrap()
                    .kind,
                5
            );
        }
    }
    assert!(h.transfer(&server,json!({"kind":"ReceiveFile","streamId":5,"path":h.root.path().join("private/forbidden"),"fileSize":0})).await.is_err());
}
#[tokio::test]
async fn releasing_paused_receive_waits_for_cleanup_and_empty_file_needs_trailer() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    let target = h.root.path().join("empty");
    let stream = h.write_stream(&client, &server).await;
    let receiver=h.transfer(&server,json!({"kind":"ReceiveFile","streamId":stream,"path":target,"fileSize":0,"initiallyPaused":true})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(
        h.transfer_status(&receiver, "GET", false).await["complete"],
        false
    );
    h.session.release_wait(&receiver).await;
    assert!(!target.exists());
    h.frame(&client, 5).await;
    let stream = h.write_stream(&client, &server).await;
    let receiver = h
        .transfer(
            &server,
            json!({"kind":"ReceiveFile","streamId":stream,"path":target,"fileSize":0}),
        )
        .await
        .unwrap();
    assert_eq!(
        h.transfer_status(&receiver, "GET", false).await["complete"],
        false
    );
    h.control(&client, json!({"operation":"trailer","streamId":stream}))
        .await
        .unwrap();
    assert_eq!(h.complete(&receiver).await["error"], "");
    assert_eq!(std::fs::metadata(&target).unwrap().len(), 0);
}

fn stream_payload(kind: &str) -> Vec<i8> {
    let mut bytes = vec![10, kind.len() as u8];
    bytes.extend(kind.as_bytes());
    bytes.into_iter().map(|b| b as i8).collect()
}
#[tokio::test]
async fn fsar_none_and_zstd_stream_files_directories_and_prepare_approvals() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    let file = h.root.path().join("source");
    let empty = h.root.path().join("empty-source");
    let data = vec![131; 257 * 1024 + 17];
    std::fs::write(&file, &data).unwrap();
    std::fs::write(&empty, b"").unwrap();
    for codec in [0, 1] {
        let target = h.root.path().join(format!("archive-{codec}"));
        let read = json!({"options":{"codec":codec},"entries":[
            {"sourcePath":"unused-directory","relativePath":"目录","directory":true},
            {"sourcePath":file,"relativePath":"目录/文件 .bin","size":data.len()},
            {"sourcePath":empty,"relativePath":"空文件"}]});
        let stream = h
            .control(
                &client,
                json!({"operation":"allocate","payload":stream_payload("ArchiveWrite")}),
            )
            .await
            .unwrap()["streamId"]
            .as_i64()
            .unwrap();
        let sender = h
            .transfer(
                &client,
                json!({"kind":"SendArchive","streamId":stream,"archiveRead":read}),
            )
            .await
            .unwrap();
        h.frame(&server, 2).await;
        let receiver=h.transfer(&server,json!({"kind":"ReceiveArchive","streamId":stream,"archiveWrite":{"destinationRootPath":target,"expectedEntries":3,"expectedFileBytes":data.len()},"callbackId":"prepare"})).await.unwrap();
        let session = h.session.clone();
        let prepared = Arc::new(std::sync::Mutex::new(vec![]));
        let captured = prepared.clone();
        let callbacks = tokio::spawn(async move {
            loop {
                let event = session.next_event().await.unwrap();
                if event.kind == "device-prepare-entry" {
                    captured
                        .lock()
                        .unwrap()
                        .push(serde_json::from_slice::<Value>(&event.body).unwrap());
                    session.reply(event.id, vec![], false).unwrap();
                } else {
                    assert_eq!(event.kind, "device-frames");
                }
            }
        });
        assert_eq!(h.complete(&sender).await["error"], "");
        assert_eq!(
            h.transfer_status(&receiver, "GET", false).await["complete"],
            false
        );
        h.control(&client, json!({"operation":"trailer","streamId":stream}))
            .await
            .unwrap();
        let status = h.complete(&receiver).await;
        assert_eq!(status["error"], "");
        assert_eq!(
            status["result"]["completedRelativePaths"],
            json!(["目录", "目录/文件 .bin", "空文件"])
        );
        assert_eq!(std::fs::read(target.join("目录/文件 .bin")).unwrap(), data);
        assert_eq!(std::fs::metadata(target.join("空文件")).unwrap().len(), 0);
        assert_eq!(prepared.lock().unwrap().len(), 3);
        callbacks.abort();
        let _ = callbacks.await;
        h.session.release_wait(&sender).await;
        h.session.release_wait(&receiver).await;
        while h.session.receiver.lock().await.try_recv().is_ok() {}
    }
}
fn fsar_fixture(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut frames = vec![];
    let mut size = 0;
    for (path, body) in entries {
        let mut header = vec![10, path.len() as u8];
        header.extend(path.as_bytes());
        header.extend([16, 1, 24, body.len() as u8]);
        frames.extend((header.len() as u32).to_be_bytes());
        frames.extend(header);
        frames.extend(*body);
        size += body.len();
    }
    frames.extend([0; 4]);
    assert!(frames.len() < 128 && size < 128);
    let mut wire = b"FSAR\x02".to_vec();
    wire.extend(6u32.to_be_bytes());
    wire.extend([
        16,
        entries.len() as u8,
        24,
        size as u8,
        32,
        frames.len() as u8,
    ]);
    wire.extend(frames);
    wire
}
#[tokio::test]
async fn fsar_rejects_escape_preserves_committed_entries_and_drains_late_frames() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    let target = h.root.path().join("received");
    let stream = h
        .control(
            &client,
            json!({"operation":"allocate","payload":stream_payload("ArchiveWrite")}),
        )
        .await
        .unwrap()["streamId"]
        .as_i64()
        .unwrap();
    h.control(&client, json!({"operation":"start","streamId":stream}))
        .await
        .unwrap();
    h.frame(&server, 2).await;
    let receiver=h.transfer(&server,json!({"kind":"ReceiveArchive","streamId":stream,"archiveWrite":{"destinationRootPath":target,"expectedEntries":2,"expectedFileBytes":4}})).await.unwrap();
    let wire = fsar_fixture(&[("ok", b"abc"), ("../escape", b"x")]);
    h.device(
        "POST",
        &client,
        &format!("&operation=data&streamId={stream}"),
        wire,
    )
    .await
    .unwrap();
    let status = h.complete(&receiver).await;
    assert!(!status["error"].as_str().unwrap().is_empty());
    assert_eq!(status["result"]["completedRelativePaths"], json!(["ok"]));
    assert_eq!(status["result"]["committedFileBytes"], 3);
    assert_eq!(std::fs::read(target.join("ok")).unwrap(), b"abc");
    assert!(!h.root.path().join("escape").exists());
    h.device(
        "POST",
        &client,
        &format!("&operation=data&streamId={stream}"),
        b"late".to_vec(),
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(
        h.session.receiver.lock().await.try_recv().is_err(),
        "failed archive reset before browser could send its result trailer"
    );
    h.control(&client, json!({"operation":"trailer","streamId":stream}))
        .await
        .unwrap();
    h.frame(&server, 4).await;
}
#[tokio::test]
async fn fsar_relay_validates_prelude_and_forwards_bounded_zstd_stream() {
    let h = Host::new();
    let (client, relay) = h.framed_pair().await;
    let (target, receiver_channel) = h.framed_pair().await;
    let source = h.root.path().join("source");
    let bytes = vec![17; 512 * 1024 + 9];
    std::fs::write(&source, &bytes).unwrap();
    let destination = h.root.path().join("relay-received");
    let read = json!({"options":{"codec":1},"entries":[{"sourcePath":source,"relativePath":"data","size":bytes.len()}]});
    let from = h
        .control(
            &client,
            json!({"operation":"allocate","payload":stream_payload("ArchiveWrite")}),
        )
        .await
        .unwrap()["streamId"]
        .as_i64()
        .unwrap();
    let to = h
        .control(
            &target,
            json!({"operation":"allocate","payload":stream_payload("ArchiveWrite")}),
        )
        .await
        .unwrap()["streamId"]
        .as_i64()
        .unwrap();
    let sender = h
        .transfer(
            &client,
            json!({"kind":"SendArchive","streamId":from,"archiveRead":read}),
        )
        .await
        .unwrap();
    h.frame(&relay, 2).await;
    let relay_transfer=h.transfer(&relay,json!({"kind":"Relay","streamId":from,"targetHandle":target,"targetStreamId":to,"archiveRead":read})).await.unwrap();
    h.frame(&receiver_channel, 2).await;
    let receiver=h.transfer(&receiver_channel,json!({"kind":"ReceiveArchive","streamId":to,"archiveWrite":{"destinationRootPath":destination,"expectedEntries":1,"expectedFileBytes":bytes.len()}})).await.unwrap();
    assert_eq!(h.complete(&sender).await["error"], "");
    h.control(&client, json!({"operation":"trailer","streamId":from}))
        .await
        .unwrap();
    assert_eq!(h.complete(&relay_transfer).await["error"], "");
    h.control(&target, json!({"operation":"trailer","streamId":to}))
        .await
        .unwrap();
    assert_eq!(h.complete(&receiver).await["error"], "");
    assert_eq!(std::fs::read(destination.join("data")).unwrap(), bytes);
}

#[tokio::test]
async fn fixed_length_responses_keep_handle_until_browser_finish() {
    let h = Host::new();
    let p = port(false).await;
    h.open("link-share", p, true).await;
    for bytes in [b"abc".as_slice(), b"".as_slice()] {
        let c = client();
        let peer = tokio::spawn(async move {
            let response = c
                .get(format!("http://127.0.0.1:{p}/fixed"))
                .send()
                .await
                .unwrap();
            response.bytes().await.unwrap()
        });
        let (event, id, _) = h.request().await;
        h.reply(
            event,
            json!({"status":200,"headers":[],"contentLength":bytes.len()}),
        );
        if !bytes.is_empty() {
            h.call("PUT", &format!("/body?handle={id}"), bytes.to_vec())
                .await
                .unwrap();
        }
        assert_eq!(peer.await.unwrap().as_ref(), bytes);
        let done = h
            .call("POST", &format!("/body?handle={id}"), vec![])
            .await
            .unwrap();
        assert_eq!(done.body, b"true");
        assert!(
            h.call("GET", &format!("/requests?handle={id}"), vec![])
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn completed_host_receive_retains_one_explicit_start_until_acknowledged() {
    let h = Host::new();
    let (client, server) = h.framed_pair().await;
    let stream = h
        .control(
            &client,
            json!({"operation":"allocate","payload":[10,4,82,101,97,100]}),
        )
        .await
        .unwrap()["streamId"]
        .as_i64()
        .unwrap() as i32;
    let target = h.root.path().join("fast-receive.bin");
    let transfer = h.transfer(&client, json!({"kind":"ReceiveFile","streamId":stream,"path":target,"fileSize":3,"endOffset":3}))
        .await.unwrap();
    assert_eq!(h.frame(&server, 2).await.stream, stream);
    h.device(
        "POST",
        &server,
        &format!("&operation=data&streamId={stream}"),
        b"abc".to_vec(),
    )
    .await
    .unwrap();
    h.control(&server, json!({"operation":"trailer","streamId":stream}))
        .await
        .unwrap();
    let status = h.complete(&transfer).await;
    assert_eq!(status["error"], "");
    assert_eq!(std::fs::read(&target).unwrap(), b"abc");
    // The browser awaits the native receive inside onStreamAllocated before requesting start.
    h.control(&client, json!({"operation":"start","streamId":stream}))
        .await
        .unwrap();
    assert!(
        h.control(&client, json!({"operation":"start","streamId":stream}))
            .await
            .is_err()
    );
    h.session.release_wait(&transfer).await;
}

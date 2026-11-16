use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    response::Response,
    routing::any,
};
use digest_auth::{AuthContext, AuthorizationHeader, HttpMethod};
use folderspan_headless_rust::{networks, reply::Reply, session::Session};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle};

const XML: &str = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
<d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
<d:response><d:href>/dav/%E4%B8%AD%E6%96%87%20%26.txt</d:href><d:propstat><d:prop><d:displayname>中文 &amp;.txt</d:displayname><d:getcontentlength>2097169</d:getcontentlength><d:creationdate>2020-01-01T00:00:00Z</d:creationdate><d:getlastmodified>Tue, 01 Jan 2020 00:00:00 GMT</d:getlastmodified></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
<d:response><d:href>/dav/child/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
<d:response><d:href>/outside/secret</d:href></d:response>
<d:response><d:href>/dav/%2Fbad</d:href></d:response>
</d:multistatus>"#;
const CHALLENGE: &str = r#"Digest realm="test", nonce="pinned-nonce", qop="auth, auth-int", algorithm=SHA-256, opaque="test-opaque""#;
#[derive(Clone)]
struct Seen {
    method: String,
    path: String,
    destination: String,
    overwrite: String,
    body: Vec<u8>,
}
struct Peer {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: JoinHandle<()>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn peer(auth: &'static str) -> Peer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(vec![]));
    let record = seen.clone();
    let router = Router::new().fallback(any(move |request: Request| {
        let seen = record.clone();
        async move {
            let (parts, body) = request.into_parts();
            let header = |name: &str| parts.headers.get(name).and_then(|h| h.to_str().ok()).unwrap_or("").to_owned();
            let authorization = header("authorization");
            let path = parts.uri.path().to_owned();
            let method = parts.method.to_string();
            if auth == "Digest" {
                if authorization.is_empty() {
                    assert_eq!(method, "PROPFIND", "writes must acquire Digest using a read-only probe");
                    return Response::builder().status(401).header("www-authenticate", CHALLENGE).body(Body::empty()).unwrap();
                }
                let mut answer = AuthorizationHeader::parse(&authorization).unwrap();
                assert_eq!(answer.uri, path);
                assert_eq!(answer.qop, Some(digest_auth::Qop::AUTH));
                let expected = answer.response.clone();
                answer.digest(&AuthContext::new_with_method("alice", "secret", path.as_str(), Option::<&[u8]>::None, HttpMethod::from(method.as_str())));
                assert_eq!(answer.response, expected);
            } else if auth == "Token" {
                assert_eq!(header("x-access"), "Custom token");
                assert_eq!(authorization, "Explicit authorization");
            } else {
                assert_eq!(authorization, "Basic YWxpY2U6c2VjcmV0");
            }
            if path.ends_with("/reject") {
                seen.lock().unwrap().push(Seen { method, path, destination: header("destination"), overwrite: header("overwrite"), body: vec![] });
                return Response::builder().status(401).header("www-authenticate", CHALLENGE).body(Body::empty()).unwrap();
            }
            if path.ends_with("/uncertain") {
                let body = to_bytes(body, 8 * 1024 * 1024).await.unwrap();
                seen.lock().unwrap().push(Seen { method, path, destination: header("destination"), overwrite: header("overwrite"), body: body.to_vec() });
                return Response::builder().status(500).body(Body::empty()).unwrap();
            }
            if path.ends_with("/slow") && method == "GET" {
                return Response::builder().header("content-length", "1").body(Body::from_stream(futures_util::stream::pending::<Result<Vec<u8>, std::io::Error>>())).unwrap();
            }
            let body = to_bytes(body, 8 * 1024 * 1024).await.unwrap();
            seen.lock().unwrap().push(Seen { method: method.clone(), path: path.clone(), destination: header("destination"), overwrite: header("overwrite"), body: body.to_vec() });
            let response = Response::builder();
            match method.as_str() {
                "PROPFIND" if path.ends_with("/dtd/") => response.status(207).body(Body::from(r#"<!DOCTYPE root [<!ENTITY secret SYSTEM "file:///etc/passwd">]><root>&secret;</root>"#)).unwrap(),
                "PROPFIND" => response.status(207).header("content-type", "application/xml").body(Body::from(XML)).unwrap(),
                "GET" if path.ends_with("/redirect") => response.status(302).header("location", "/outside/secret").body(Body::empty()).unwrap(),
                "GET" => response.body(Body::from(vec![119u8; 2 * 1024 * 1024 + 17])).unwrap(),
                _ => response.status(201).body(Body::empty()).unwrap(),
            }
        }
    }));
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Peer { port, seen, task }
}
fn session() -> (tempfile::TempDir, Arc<Session>) {
    let root = tempfile::tempdir().unwrap();
    let s = Session::new(root.path()).unwrap();
    (root, s)
}
async fn raw(s: &Arc<Session>, method: &str, path: &str, body: Vec<u8>) -> anyhow::Result<Reply> {
    tokio::time::timeout(
        Duration::from_secs(10),
        networks::handle(
            None,
            method,
            &format!("/api/web-ui/platform/networks{path}"),
            body,
            s,
        ),
    )
    .await?
}
async fn call(s: &Arc<Session>, method: &str, path: &str, body: Value) -> anyhow::Result<Reply> {
    raw(s, method, path, serde_json::to_vec(&body)?).await
}
fn json(reply: Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap()
}
fn id(reply: Reply) -> String {
    json(reply)["id"].as_str().unwrap().into()
}
async fn connection(s: &Arc<Session>, peer: &Peer, auth: &str) -> String {
    id(call(s, "POST", "", json!({"callbackId":"network","config":{
        "protocol":"WebDav","host":format!("http://127.0.0.1:{}/dav/",peer.port),"username":"alice","password":"secret",
        "extras":{"webdav":if auth=="Token" {json!({"authType":"Token","token":"original","tokenHeaderName":"X-Access","tokenPrefix":"Api","headers":{" X-Access ":"Custom token","Authorization":"Explicit authorization"}})} else {json!({"authType":auth})}}
    }})).await.unwrap())
}
#[tokio::test]
async fn xml_metadata_capabilities_and_mutations_match_pinned_webdav() {
    let peer = peer("Basic").await;
    let (_root, s) = session();
    let handle = connection(&s, &peer, "Basic").await;
    assert_eq!(
        json(
            call(
                &s,
                "POST",
                "/capabilities",
                json!({"handle":handle,"path":"/"})
            )
            .await
            .unwrap()
        ),
        json!({"read":true,"write":true,"delete":true,"rename":true,"sync":true})
    );
    let cursor = id(call(
        &s,
        "POST",
        "/directories",
        json!({"handle":handle,"path":"/"}),
    )
    .await
    .unwrap());
    let entries = json(
        call(
            &s,
            "GET",
            &format!("/directories?handle={cursor}"),
            Value::Null,
        )
        .await
        .unwrap(),
    );
    assert_eq!(entries["entries"].as_array().unwrap().len(), 2);
    let file = &entries["entries"][0];
    assert_eq!(file["name"], "中文 &.txt");
    assert_eq!(file["path"], "/中文 &.txt");
    assert_eq!(file["size"], 2 * 1024 * 1024 + 17);
    assert_eq!(file["createdDate"], 1_577_836_800_000i64);
    assert_eq!(file["updatedDate"], 0); // The pinned ordinary WebDAV parser accepts ISO instants only.
    assert_eq!(entries["entries"][1]["createdDate"], -1);
    assert_eq!(entries["entries"][1]["path"], "/child/");
    for (op, path, to, directory) in [
        ("/mkdir", "/child", "", true),
        ("/create", "/中文 &.txt", "", false),
        ("/copy", "/source", "/目标 #.txt", false),
        ("/rename", "/source", "/renamed", false),
        ("/move", "/source", "/moved", false),
        ("/delete", "/child", "", true),
    ] {
        assert_eq!(
            json(
                call(
                    &s,
                    "POST",
                    op,
                    json!({"handle":handle,"path":path,"newPath":to,"isDirectory":directory})
                )
                .await
                .unwrap()
            ),
            true
        );
    }
    let before = peer.seen.lock().unwrap().len();
    for (path, to) in [
        ("/", "/target"),
        ("/a", "/a"),
        ("/a", "/a/child"),
        ("/../escape", "/target"),
    ] {
        assert!(
            call(
                &s,
                "POST",
                "/move",
                json!({"handle":handle,"path":path,"newPath":to})
            )
            .await
            .is_err()
        );
    }
    assert_eq!(peer.seen.lock().unwrap().len(), before);
    assert!(
        call(
            &s,
            "POST",
            "/delete-empty-directory",
            json!({"handle":handle,"path":"/child"})
        )
        .await
        .is_err()
    );
    assert!(
        call(
            &s,
            "POST",
            "/directories",
            json!({"handle":handle,"path":"/dtd"})
        )
        .await
        .is_err()
    );
    let seen = peer.seen.lock().unwrap().clone();
    let copy = seen.iter().find(|r| r.method == "COPY").unwrap();
    assert_eq!(
        copy.destination,
        format!(
            "http://127.0.0.1:{}/dav/%E7%9B%AE%E6%A0%87%20%23.txt",
            peer.port
        )
    );
    assert_eq!(copy.overwrite, "T");
    let moves = seen
        .iter()
        .filter(|r| r.method == "MOVE")
        .collect::<Vec<_>>();
    assert_eq!(moves[0].overwrite, "T");
    assert_eq!(moves[1].overwrite, "F");
    assert!(
        seen.iter()
            .any(|r| r.method == "MKCOL" && r.path == "/dav/child/")
    );
    assert!(
        seen.iter()
            .any(|r| r.method == "DELETE" && r.path == "/dav/child/")
    );
    s.close_wait().await;
}
#[tokio::test]
async fn token_headers_override_and_digest_works_for_read_and_nonreplayed_write() {
    for auth in ["Token", "Digest"] {
        let peer = peer(auth).await;
        let (_root, s) = session();
        let handle = connection(&s, &peer, auth).await;
        call(
            &s,
            "POST",
            "/directories",
            json!({"handle":handle,"path":"/"}),
        )
        .await
        .unwrap();
        call(
            &s,
            "POST",
            "/create",
            json!({"handle":handle,"path":"/created"}),
        )
        .await
        .unwrap();
        let transfer = id(call(
            &s,
            "POST",
            "/upload",
            json!({"handle":handle,"path":"/upload","size":3}),
        )
        .await
        .unwrap());
        raw(
            &s,
            "PUT",
            &format!("/uploads?handle={transfer}"),
            b"abc".to_vec(),
        )
        .await
        .unwrap();
        assert_eq!(
            json(
                call(
                    &s,
                    "POST",
                    &format!("/uploads?handle={transfer}"),
                    Value::Null
                )
                .await
                .unwrap()
            ),
            true
        );
        if auth == "Digest" {
            assert!(
                call(
                    &s,
                    "POST",
                    "/create",
                    json!({"handle":handle,"path":"/reject"})
                )
                .await
                .is_err()
            );
            assert_eq!(
                peer.seen
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|r| r.path == "/dav/reject")
                    .count(),
                1
            );
        }
        s.close_wait().await;
    }
}
#[tokio::test]
async fn streaming_upload_download_owns_connections_and_checks_lengths() {
    let peer = peer("Basic").await;
    let (_root, s) = session();
    let handle = connection(&s, &peer, "Basic").await;
    let size = 2 * 1024 * 1024 + 17;
    let transfer = id(call(
        &s,
        "POST",
        "/upload",
        json!({"handle":handle,"path":"/large","size":size}),
    )
    .await
    .unwrap());
    s.release_wait(&handle).await;
    for bytes in vec![93u8; size].chunks(64 * 1024) {
        assert_eq!(
            json(
                raw(
                    &s,
                    "PUT",
                    &format!("/uploads?handle={transfer}"),
                    bytes.to_vec()
                )
                .await
                .unwrap()
            ),
            true
        );
    }
    assert_eq!(
        json(
            call(
                &s,
                "POST",
                &format!("/uploads?handle={transfer}"),
                Value::Null
            )
            .await
            .unwrap()
        ),
        true
    );
    assert_eq!(
        peer.seen
            .lock()
            .unwrap()
            .iter()
            .find(|r| r.path == "/dav/large")
            .unwrap()
            .body,
        vec![93; size]
    );
    s.release_wait(&transfer).await;
    let handle = connection(&s, &peer, "Basic").await;
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":handle,"path":"/large","size":9}),
    )
    .await
    .unwrap());
    s.release_wait(&handle).await;
    let mut data = vec![];
    loop {
        let reply = call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null,
        )
        .await
        .unwrap();
        assert!(reply.body.len() <= 64 * 1024);
        let end = reply.headers["x-folderspan-end"] == "true";
        if !end {
            assert_eq!(reply.headers["x-folderspan-size"], size.to_string());
        }
        data.extend(reply.body);
        if end {
            break;
        }
    }
    assert_eq!(data, vec![119; size]);
    s.release_wait(&transfer).await;
    let handle = connection(&s, &peer, "Basic").await;
    for (declared, bytes) in [(3, b"ab".as_slice()), (1, b"ab".as_slice())] {
        let transfer = id(call(
            &s,
            "POST",
            "/upload",
            json!({"handle":handle,"path":"/mismatch","size":declared}),
        )
        .await
        .unwrap());
        let sent = raw(
            &s,
            "PUT",
            &format!("/uploads?handle={transfer}"),
            bytes.to_vec(),
        )
        .await;
        if sent.is_ok() {
            let ended = call(
                &s,
                "POST",
                &format!("/uploads?handle={transfer}"),
                Value::Null,
            )
            .await;
            assert_eq!(
                ended
                    .map(|r| r.status)
                    .unwrap_or_else(|e| Reply::from_error(e).status),
                409
            );
        }
        s.release_wait(&transfer).await;
    }
    let transfer = id(call(
        &s,
        "POST",
        "/upload",
        json!({"handle":handle,"path":"/uncertain","size":3}),
    )
    .await
    .unwrap());
    raw(
        &s,
        "PUT",
        &format!("/uploads?handle={transfer}"),
        b"abc".to_vec(),
    )
    .await
    .unwrap();
    let ended = call(
        &s,
        "POST",
        &format!("/uploads?handle={transfer}"),
        Value::Null,
    )
    .await;
    assert_eq!(
        ended
            .map(|r| r.status)
            .unwrap_or_else(|e| Reply::from_error(e).status),
        500
    );
    assert_eq!(
        peer.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.path == "/dav/uncertain")
            .count(),
        1
    );
    s.close_wait().await;
}
#[tokio::test]
async fn cancel_wakes_pending_download_and_redirect_is_not_followed() {
    let peer = peer("Basic").await;
    let (_root, s) = session();
    let handle = connection(&s, &peer, "Basic").await;
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":handle,"path":"/slow","size":1}),
    )
    .await
    .unwrap());
    let pending = {
        let s = s.clone();
        let transfer = transfer.clone();
        tokio::spawn(async move {
            call(
                &s,
                "GET",
                &format!("/downloads?handle={transfer}"),
                Value::Null,
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!pending.is_finished());
    s.release_wait(&transfer).await;
    assert!(pending.await.unwrap().is_err());
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":handle,"path":"/redirect"}),
    )
    .await
    .unwrap());
    assert!(
        call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null
        )
        .await
        .is_err()
    );
    assert!(
        !peer
            .seen
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.path == "/outside/secret")
    );
    s.close_wait().await;
}

#[tokio::test]
async fn release_unblocks_backpressured_upload_without_replaying() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let writes = Arc::new(AtomicUsize::new(0));
    let hits = writes.clone();
    let server = tokio::spawn(async move {
        let router = Router::new().fallback(any(move |request: Request| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                let _request = request;
                std::future::pending::<Response>().await
            }
        }));
        axum::serve(listener, router).await.unwrap();
    });
    let (_root, s) = session();
    let handle = id(call(
        &s,
        "POST",
        "",
        json!({"callbackId":"network","config":{"protocol":"WebDav",
        "host":format!("http://127.0.0.1:{port}/dav/"),"username":"","password":""}}),
    )
    .await
    .unwrap());
    let transfer = id(call(
        &s,
        "POST",
        "/upload",
        json!({"handle":handle,"path":"/held","size":1024*1024*1024}),
    )
    .await
    .unwrap());
    let mut stalled = None;
    for _ in 0..32 {
        let s = s.clone();
        let path = format!("/uploads?handle={transfer}");
        let mut pending =
            tokio::spawn(async move { raw(&s, "PUT", &path, vec![1; 1024 * 1024]).await });
        match tokio::time::timeout(Duration::from_millis(100), &mut pending).await {
            Ok(result) => {
                result.unwrap().unwrap();
            }
            Err(_) => {
                stalled = Some(pending);
                break;
            }
        }
    }
    let pending = stalled.expect("a non-reading peer must apply bounded backpressure");
    s.release_wait(&transfer).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    s.close_wait().await;
    server.abort();
    let _ = server.await;
}

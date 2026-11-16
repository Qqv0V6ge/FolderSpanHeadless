use folderspan_headless_rust::{
    config::{Config, Credentials},
    server::{App, serve},
    wire::{Header, Packet},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn http_https_websocket_files_and_logout_share_one_port() {
    let root = tempfile::tempdir_in(
        folderspan_headless_rust::config::canonical_path(&std::env::temp_dir()).unwrap(),
    )
    .unwrap();
    let data = root.path().join("web").join("private-data");
    std::fs::create_dir_all(&data).unwrap();
    let web = root.path().join("web");
    std::fs::create_dir_all(&web).unwrap();
    std::fs::write(web.join("index.html"), "fixed web artifact").unwrap();
    let asset = vec![7u8; 2 * 1024 * 1024 + 17];
    std::fs::write(web.join("large.bin"), &asset).unwrap();
    let (credentials, key) = Credentials::load(&data, false).unwrap();
    let key = key.unwrap();
    let config = Config {
        data_dir: data,
        web_root: web,
        port: 0,
        reset_key: false,
    };
    let app = App::new(config, credentials).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = CancellationToken::new();
    let task = tokio::spawn(serve(listener, app, stop.clone()));
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(
        client
            .get(format!("{base}/private-data/web-ui-key.sha256"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let bootstrap: Value = client
        .get(format!("https://127.0.0.1:{port}/api/web-ui/bootstrap"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bootstrap["protocolVersion"], 1);
    assert_eq!(
        client
            .get(&base)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "fixed web artifact"
    );
    assert_eq!(
        client.head(&base).send().await.unwrap().headers()["content-length"],
        "18"
    );
    let downloaded = client
        .get(format!("{base}/large.bin"))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();
    assert_eq!(downloaded.as_ref(), asset.as_slice());
    let bad = client
        .post(format!("{base}/api/web-ui/login"))
        .json(&json!({"secret":key,"protocolVersion":4}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 426);
    let hostile = client
        .get(format!("{base}/api/web-ui/bootstrap"))
        .header("Host", "attacker.example")
        .send()
        .await
        .unwrap();
    assert_eq!(hostile.status(), 403);
    let preflight = client
        .request(reqwest::Method::OPTIONS, format!("{base}/api/web-ui/login"))
        .header("Origin", "https://independent-web.example")
        .header("Access-Control-Request-Method", "POST")
        .header("Access-Control-Request-Headers", "content-type")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 204);
    assert_eq!(
        preflight.headers()["access-control-allow-origin"],
        "https://independent-web.example"
    );
    let cross_origin = client
        .get(format!("{base}/api/web-ui/bootstrap"))
        .header("Origin", "https://independent-web.example")
        .send()
        .await
        .unwrap();
    let exposed = cross_origin.headers()["access-control-expose-headers"]
        .to_str()
        .unwrap()
        .to_ascii_lowercase();
    assert!(
        exposed.contains("x-folderspan-device-feedback-timing")
            && exposed.contains("x-folderspan-host-time")
    );
    let login: Value = client
        .post(format!("{base}/api/web-ui/login"))
        .json(&json!({"secret":key,"protocolVersion":1}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["sessionToken"].as_str().unwrap();
    assert_eq!(login["host"]["fingerprint"].as_str().unwrap().len(), 64);
    let unauth = client
        .get(format!(
            "{base}/api/web-ui/platform/files/content?path=/etc/passwd"
        ))
        .header("Cookie", format!("folderspan_web_ui_session={token}"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);
    let (mut ws, _) = connect_async(format!("ws://127.0.0.1:{port}/api/web-ui/socket"))
        .await
        .unwrap();
    let mut auth = Packet::new("auth");
    auth.header.token = token.into();
    ws.send(Message::Binary(auth.encode().unwrap().into()))
        .await
        .unwrap();
    assert_eq!(receive(&mut ws).await.header.kind, "authenticated");
    let file = root.path().join("测试 .txt");
    let body = serde_json::to_vec(&json!({"path":file})).unwrap();
    let mut p = Packet::new("request");
    p.header = Header {
        kind: "request".into(),
        id: 1,
        method: "POST".into(),
        path: "/api/web-ui/platform/files/create".into(),
        content_type: "application/json".into(),
        ..Header::default()
    };
    p.body = body;
    ws.send(Message::Binary(p.encode().unwrap().into()))
        .await
        .unwrap();
    assert_eq!(receive(&mut ws).await.header.status, 200);
    let path =
        url::form_urlencoded::byte_serialize(file.to_str().unwrap().as_bytes()).collect::<String>();
    let put = client
        .put(format!(
            "{base}/api/web-ui/platform/files/content?path={path}&size=6&offset=0"
        ))
        .header("X-FolderSpan-WebUi-Session", token)
        .header("X-FolderSpan-WebUi-Version", "1")
        .body("abcdef")
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), 200);
    let get = client
        .get(format!(
            "{base}/api/web-ui/platform/files/content?path={path}&offset=2&length=3"
        ))
        .header("X-FolderSpan-WebUi-Session", token)
        .header("X-FolderSpan-WebUi-Version", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(get.headers()["content-range"], "bytes 2-4/6");
    assert_eq!(get.text().await.unwrap(), "cde");
    let invalid = client
        .get(format!("{base}/api/web-ui/platform/files/info?path={path}"))
        .header("X-FolderSpan-WebUi-Session", token)
        .header("X-FolderSpan-WebUi-Version", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 426);
    ws.close(None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let get = client
        .get(format!(
            "{base}/api/web-ui/platform/files/content?path={path}"
        ))
        .header("X-FolderSpan-WebUi-Session", token)
        .header("X-FolderSpan-WebUi-Version", "1")
        .send()
        .await
        .unwrap();
    assert_eq!(get.status(), 401);
    let malformed = client
        .post(format!("{base}/api/web-ui/login"))
        .json(&json!({"secret":null,"protocolVersion":1}))
        .send()
        .await
        .unwrap();
    assert_eq!(malformed.status(), 400);
    let mut tokens = vec![];
    for _ in 0..16 {
        let value: Value = client
            .post(format!("{base}/api/web-ui/login"))
            .json(&json!({"secret":key,"protocolVersion":1}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        tokens.push(value["sessionToken"].as_str().unwrap().to_string());
    }
    let full = client
        .post(format!("{base}/api/web-ui/login"))
        .json(&json!({"secret":key,"protocolVersion":1}))
        .send()
        .await
        .unwrap();
    assert_eq!(full.status(), 429);
    for token in tokens {
        assert_eq!(
            client
                .post(format!("{base}/api/web-ui/logout"))
                .header("X-FolderSpan-WebUi-Session", token)
                .header("X-FolderSpan-WebUi-Version", "1")
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
    }
    stop.cancel();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
async fn receive(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Packet {
    loop {
        match ws.next().await.unwrap().unwrap() {
            Message::Binary(b) => return Packet::decode(&b).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}

use folderspan_headless::{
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
        folderspan_headless::config::canonical_path(&std::env::temp_dir()).unwrap(),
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
        bind_address: None,
        port: 0,
        reset_key: false,
    };
    let app = App::new(config, credentials).unwrap();
    let private_data_path = serde_json::to_value(&app.config.data_dir).unwrap();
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
    let host = &login["host"];
    let sensitive_paths = host["sensitivePaths"].as_array().unwrap();
    assert!(sensitive_paths.iter().any(|rule| {
        rule["path"] == private_data_path
            && rule["sensitivity"] == "critical"
            && rule["descendants"] == true
    }));
    assert_eq!(
        sensitive_paths
            .iter()
            .filter(|rule| rule["sensitivity"] == "none")
            .collect::<Vec<_>>(),
        vec![
            &json!({"path": host["cache"], "sensitivity":"none", "category":"", "descendants":true})
        ]
    );
    assert_eq!(login["host"]["fingerprint"].as_str().unwrap().len(), 64);
    assert!(login["host"].get("directInviteVersion").is_none());
    assert_eq!(
        login["host"]["officialSignalingGateway"],
        if cfg!(feature = "pro") {
            "wss://api.folderspan.com/api/v1/webrtc/ws"
        } else {
            ""
        }
    );
    let certificate = login["host"]["deviceCertificatePem"].as_str().unwrap();
    assert!(certificate.starts_with("-----BEGIN CERTIFICATE-----"));
    assert!(login["host"]["privateKey"].is_null());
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
    let opened = command(
        &mut ws,
        2,
        "POST",
        "/api/web-ui/platform/storage/content/open",
        b"{}".to_vec(),
    )
    .await;
    assert_eq!(opened.header.status, 200);
    let handle = serde_json::from_slice::<Value>(&opened.body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let task_reference = "00000000-0000-4000-8000-000000000017";
    let staged=command(&mut ws,3,"POST","/api/web-ui/platform/storage/content/stage",
        serde_json::to_vec(&json!({"handle":handle,"taskKey":17,"taskReference":task_reference,"entryId":"runtime"})).unwrap()).await;
    assert_eq!(staged.header.status, 200);
    let staged_path: String = serde_json::from_slice(&staged.body).unwrap();
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query
        .append_pair("handle", &handle)
        .append_pair("taskKey", "17")
        .append_pair("taskReference", task_reference)
        .append_pair("path", &staged_path);
    let private_path =
        "/api/web-ui/platform/storage/content/private-file?".to_owned() + &query.finish();
    let written = command(
        &mut ws,
        4,
        "PUT",
        &(private_path.clone() + "&size=6&offset=0"),
        b"abcdef".to_vec(),
    )
    .await;
    assert_eq!(written.header.status, 200);
    let read = command(
        &mut ws,
        5,
        "GET",
        &(private_path.clone() + "&offset=2&length=3"),
        Vec::new(),
    )
    .await;
    assert_eq!(read.header.status, 200);
    assert_eq!(read.body, b"cde");
    let metadata = command(
        &mut ws,
        6,
        "GET",
        &(private_path.clone() + "&metadata=true"),
        Vec::new(),
    )
    .await;
    assert_eq!(metadata.header.status, 200);
    let metadata: Value = serde_json::from_slice(&metadata.body).unwrap();
    assert_eq!(metadata["size"], 6);
    assert_eq!(
        client
            .get(format!("{base}{private_path}"))
            .header("X-FolderSpan-WebUi-Session", token)
            .header("X-FolderSpan-WebUi-Version", "1")
            .send()
            .await
            .unwrap()
            .status(),
        426
    );
    let ordinary_config = json!({"protocol":"WebDav","host":"http://127.0.0.1:9/no-network","username":"","password":"",
        "extras":{"cloud":{"connectionId":"content-runtime-fixture"}}});
    let publishing=command(&mut ws,7,"POST","/api/web-ui/platform/storage/content/stage",
        serde_json::to_vec(&json!({"handle":handle,"taskKey":17,"taskReference":task_reference,"entryId":"publish"})).unwrap()).await;
    assert_eq!(publishing.header.status, 200);
    let publishing: String = serde_json::from_slice(&publishing.body).unwrap();
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query
        .append_pair("handle", &handle)
        .append_pair("taskKey", "17")
        .append_pair("taskReference", task_reference)
        .append_pair("path", &publishing)
        .append_pair("size", "9")
        .append_pair("offset", "0");
    assert_eq!(
        command(
            &mut ws,
            8,
            "PUT",
            &("/api/web-ui/platform/storage/content/private-file?".to_owned() + &query.finish()),
            b"published".to_vec()
        )
        .await
        .header
        .status,
        200
    );
    std::fs::write(&file, b"previous destination").unwrap();
    let mut plaintext_metadata = metadata.clone();
    plaintext_metadata["path"] = json!("/synthetic-plain-input");
    plaintext_metadata["size"] = json!(9);
    assert_eq!(command(&mut ws,9,"POST","/api/web-ui/platform/storage/content/publish",
        serde_json::to_vec(&json!({"handle":handle,"taskKey":17,"taskReference":task_reference,
            "stagedPath":publishing,"destinationPath":file,"file":plaintext_metadata,"config":ordinary_config})).unwrap())
        .await.header.status,200);
    assert_eq!(std::fs::read(&file).unwrap(), b"published");
    assert!(!std::path::Path::new(&publishing).exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    let prepared = command(
        &mut ws,
        10,
        "POST",
        "/api/web-ui/platform/storage/content/prepare",
        serde_json::to_vec(
            &json!({"handle":handle,"taskKey":17,"taskReference":task_reference,
            "entryId":"runtime","stagedPath":staged_path,"file":metadata,
            "config":ordinary_config}),
        )
        .unwrap(),
    )
    .await;
    assert_eq!(prepared.header.status, 200);
    assert_eq!(prepared.body, b"null");
    assert!(!std::path::Path::new(&staged_path).exists());
    assert_eq!(
        command(
            &mut ws,
            11,
            "GET",
            &(private_path.clone() + "&metadata=true"),
            Vec::new()
        )
        .await
        .header
        .status,
        409
    );
    assert_eq!(
        command(&mut ws, 12, "DELETE", &private_path, Vec::new())
            .await
            .header
            .status,
        200
    );
    assert_eq!(
        command(
            &mut ws,
            13,
            "POST",
            "/api/web-ui/platform/storage/content/unknown",
            serde_json::to_vec(
                &json!({"handle":handle,"config":ordinary_config,"target":{"path":"/"}})
            )
            .unwrap()
        )
        .await
        .header
        .status,
        409
    );
    assert_eq!(command(&mut ws,14,"POST","/api/web-ui/platform/storage/content/record",
        serde_json::to_vec(&json!({"handle":handle,"config":ordinary_config,"taskKey":17,"taskReference":task_reference})).unwrap())
        .await.header.status,400);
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
    let public_key = command(
        &mut ws,
        10000,
        "POST",
        "/api/web-ui/platform/devices/certificate-key",
        certificate.as_bytes().to_vec(),
    )
    .await;
    assert_eq!(public_key.header.status, 200);
    assert_eq!(
        serde_json::from_slice::<Value>(&public_key.body).unwrap(),
        login["host"]["publicKey"],
    );
    let invalid_gateway = command(
        &mut ws,
        10001,
        "POST",
        "/api/web-ui/platform/devices/official-signaling/open",
        serde_json::to_vec(&json!({"gatewayUrl":"wss://fixture.example/ws","headers":{}})).unwrap(),
    )
    .await;
    assert_eq!(
        invalid_gateway.header.status,
        if cfg!(feature = "pro") { 400 } else { 404 }
    );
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
type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;
async fn command(ws: &mut Socket, id: i64, method: &str, path: &str, body: Vec<u8>) -> Packet {
    let mut packet = Packet::new("request");
    packet.header = Header {
        kind: "request".into(),
        id,
        method: method.into(),
        path: path.into(),
        content_type: "application/json".into(),
        ..Header::default()
    };
    packet.body = body;
    ws.send(Message::Binary(packet.encode().unwrap().into()))
        .await
        .unwrap();
    receive(ws).await
}

async fn receive(ws: &mut Socket) -> Packet {
    loop {
        match ws.next().await.unwrap().unwrap() {
            Message::Binary(b) => return Packet::decode(&b).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}

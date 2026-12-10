use anyhow::Result;
use folderspan_headless::{
    access::{Access, Credentials, DirectoryGrant, Feature},
    config::{Config, Settings, canonical_path},
    server,
    wire::{self, Packet},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn issued_access_is_enforced_on_http_and_websocket() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = canonical_path(dir.path())?;
    let data = root.join("data");
    let share = root.join("share");
    let readonly = share.join("readonly");
    let sibling = root.join("share-other");
    let web = root.join("web");
    for path in [&data, &readonly, &sibling, &web] {
        std::fs::create_dir_all(path)?;
    }
    std::fs::write(readonly.join("letter"), b"read-only")?;
    std::fs::write(sibling.join("letter"), b"private")?;
    std::fs::write(share.join("writable"), b"original")?;
    std::fs::write(web.join("index.html"), b"<main>Ready</main>")?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&sibling, share.join("alias"))?;

    let mut keys = Credentials::load(&data)?;
    let full = keys.add("Full".into(), Access::Full)?;
    let scoped = keys.add(
        "Scoped".into(),
        Access::Scoped {
            features: BTreeSet::from([Feature::Storage]),
            directories: vec![
                DirectoryGrant {
                    path: share.clone(),
                    write: true,
                },
                DirectoryGrant {
                    path: readonly.clone(),
                    write: false,
                },
            ],
        },
    )?;
    keys.save(&data)?;
    let cfg = Config {
        data_dir: data.clone(),
        settings: Settings {
            web_root: web,
            bind_address: Some("127.0.0.1".parse()?),
            port: 0,
            allowed_origins: String::new(),
        },
    };
    let app = server::App::new(cfg, Credentials::load(&data)?)?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let address = listener.local_addr()?;
    let cancel = CancellationToken::new();
    let serving = tokio::spawn(server::serve(listener, app, cancel.clone()));
    let base = format!("http://{address}");
    let client = reqwest::Client::builder().no_proxy().build()?;
    let login = |secret: &str| {
        client
            .post(format!("{base}/api/web-ui/login"))
            .json(&json!({"secret":secret,"protocolVersion":wire::VERSION}))
            .send()
    };
    assert_eq!(
        client.get(&base).send().await?.text().await?,
        "<main>Ready</main>"
    );
    let full_session: Value = login(&full).await?.error_for_status()?.json().await?;
    assert!(
        full_session["host"]["roots"]
            .as_array()
            .is_some_and(|roots| !roots.is_empty())
    );
    assert_eq!(
        full_session["host"]["downloadManager"],
        json!({"version":1,"destinations":["local","network","device"],"deviceRelay":true,"requestOptions":true,"conflictModes":true,"sourceProbe":true,"maxConnections":16,"cloudDestinations":cfg!(feature = "pro")})
    );
    let session: Value = login(&scoped).await?.error_for_status()?.json().await?;
    assert!(session["host"]["downloadManager"].is_null());
    let token = session["sessionToken"].as_str().unwrap();
    let relay = "/api/web-ui/platform/devices/download-relay";
    let full_token = full_session["sessionToken"].as_str().unwrap();
    let relay_open = json!({"fingerprint":"0".repeat(64)});
    assert_eq!(
        client
            .post(format!("{base}{relay}"))
            .header("X-FolderSpan-WebUi-Session", full_token)
            .header("X-FolderSpan-WebUi-Version", "1")
            .json(&relay_open)
            .send()
            .await?
            .status(),
        426
    );
    let mut relay_socket = authenticated_socket(address, full_token).await?;
    let reply = platform_command(
        &mut relay_socket,
        1,
        "POST",
        relay,
        serde_json::to_vec(&relay_open)?,
    )
    .await?;
    assert_eq!(reply.header.status, 200);
    let relay_handle: Value = serde_json::from_slice(&reply.body)?;
    let relay_handle = relay_handle["relayHandle"].as_str().unwrap();
    let read_path = format!("{relay}?handle={relay_handle}&operation=read");
    let reply = platform_command(&mut relay_socket, 2, "GET", &read_path, vec![]).await?;
    assert_eq!(reply.header.status, 200);
    assert_eq!(reply.body.first(), Some(&22)); // TLS handshake record
    assert!(reply.body.len() <= 16 * 1024);
    let close_path = format!("{relay}?handle={relay_handle}");
    let reply = platform_command(&mut relay_socket, 3, "DELETE", &close_path, vec![]).await?;
    assert_eq!(reply.header.status, 204);
    let reply = platform_command(&mut relay_socket, 4, "GET", &read_path, vec![]).await?;
    assert_eq!(reply.header.status, 409);
    relay_socket.close(None).await?;
    assert_eq!(session["host"]["roots"][0]["path"], json!(share));
    assert_eq!(session["host"]["roots"][1]["path"], json!(readonly));
    assert_eq!(session["host"]["roots"].as_array().unwrap().len(), 2);
    let query = |path: &Path| {
        url::form_urlencoded::Serializer::new(String::new())
            .append_pair("path", path.to_str().unwrap())
            .finish()
    };
    let body_request = |method: reqwest::Method, path: &Path| {
        client
            .request(
                method,
                format!(
                    "{base}/api/web-ui/platform/files/content?{}&size=3&offset=0",
                    query(path)
                ),
            )
            .header("X-FolderSpan-WebUi-Session", token)
            .header("X-FolderSpan-WebUi-Version", "1")
    };
    assert_eq!(
        body_request(reqwest::Method::GET, &readonly.join("letter"))
            .send()
            .await?
            .text()
            .await?,
        "read-only"
    );
    for path in [readonly.join("letter"), sibling.join("letter")] {
        assert_eq!(
            body_request(reqwest::Method::PUT, &path)
                .body("new")
                .send()
                .await?
                .status(),
            403
        );
    }
    #[cfg(unix)]
    assert_eq!(
        body_request(reqwest::Method::GET, &share.join("alias/letter"))
            .send()
            .await?
            .status(),
        403
    );
    assert_eq!(
        body_request(reqwest::Method::PUT, &share.join("writable"))
            .body("new")
            .send()
            .await?
            .status(),
        200
    );
    assert_eq!(std::fs::read(share.join("writable"))?, b"new");

    let (mut ws, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/web-ui/socket")).await?;
    let mut auth = Packet::new("auth");
    auth.header.token = token.to_owned();
    ws.send(Message::Binary(auth.encode()?.into())).await?;
    let ready = timeout(std::time::Duration::from_secs(5), ws.next())
        .await?
        .unwrap()?;
    assert_eq!(
        Packet::decode(&ready.into_data())?.header.kind,
        "authenticated"
    );

    let delete = format!("/api/web-ui/platform/files/tree?{}", query(&share));
    let cases = [
        (
            "GET",
            "/api/web-ui/platform/storage/accounts",
            json!(null),
            200,
        ),
        ("GET", "/api/web-ui/platform/files/roots", json!(null), 200),
        (
            "POST",
            "/api/web-ui/platform/files/move",
            json!({"from":share.join("writable"),"to":readonly.join("moved")}),
            403,
        ),
        ("DELETE", delete.as_str(), json!(null), 403),
        (
            "POST",
            "/api/web-ui/platform/listeners",
            json!({"port":12987,"kind":"link-share","callbackId":"test"}),
            403,
        ),
        (
            "POST",
            "/api/web-ui/platform/listeners",
            json!({"port":12987,"kind":"mcp","callbackId":"test"}),
            403,
        ),
        (
            "POST",
            "/api/web-ui/platform/listeners",
            json!({"port":12987,"kind":"device","callbackId":"test"}),
            403,
        ),
        (
            "POST",
            "/api/web-ui/platform/devices/sign",
            json!(null),
            403,
        ),
        (
            "POST",
            "/api/web-ui/platform/http/clients",
            json!(null),
            403,
        ),
    ];
    for (index, (method, path, body, status)) in cases.into_iter().enumerate() {
        let mut request = Packet::new("request");
        request.header.id = index as i64 + 1;
        request.header.path = path.to_owned();
        request.header.method = method.to_owned();
        if !body.is_null() {
            request.body = serde_json::to_vec(&body)?;
        }
        ws.send(Message::Binary(request.encode()?.into())).await?;
        let response = timeout(std::time::Duration::from_secs(5), ws.next())
            .await?
            .unwrap()?;
        let response = Packet::decode(&response.into_data())?;
        assert_eq!(response.header.status, status, "{method} {path}");
    }
    ws.close(None).await?;
    assert_eq!(std::fs::read(readonly.join("letter"))?, b"read-only");
    assert!(!readonly.join("moved").exists());
    cancel.cancel();
    serving.await??;
    Ok(())
}

type ManagementSocket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn authenticated_socket(
    address: std::net::SocketAddr,
    token: &str,
) -> Result<ManagementSocket> {
    let (mut socket, _) =
        tokio_tungstenite::connect_async(format!("ws://{address}/api/web-ui/socket")).await?;
    let mut packet = Packet::new("auth");
    packet.header.token = token.into();
    socket
        .send(Message::Binary(packet.encode()?.into()))
        .await?;
    let ready = timeout(std::time::Duration::from_secs(5), socket.next())
        .await?
        .unwrap()?;
    assert_eq!(
        Packet::decode(&ready.into_data())?.header.kind,
        "authenticated"
    );
    Ok(socket)
}

async fn download_command(
    socket: &mut ManagementSocket,
    id: i64,
    method: &str,
    suffix: &str,
    body: Value,
    status: u16,
) -> Result<Value> {
    let path = format!("/api/web-ui/platform/downloads{suffix}");
    let payload = if body.is_null() {
        vec![]
    } else {
        serde_json::to_vec(&body)?
    };
    let response = platform_command(socket, id, method, &path, payload).await?;
    assert_eq!(response.header.status, status, "{method} {suffix}");
    let clear = String::from_utf8(response.body)?;
    assert!(
        !clear.contains("fake-token")
            && !clear.contains("fake-cookie")
            && !clear.contains("admission_digest")
    );
    Ok(serde_json::from_str(&clear)?)
}

async fn platform_command(
    socket: &mut ManagementSocket,
    id: i64,
    method: &str,
    path: &str,
    body: Vec<u8>,
) -> Result<Packet> {
    let mut packet = Packet::new("request");
    packet.header.id = id;
    packet.header.method = method.into();
    packet.header.path = path.into();
    packet.body = body;
    socket
        .send(Message::Binary(packet.encode()?.into()))
        .await?;
    let message = timeout(std::time::Duration::from_secs(5), socket.next())
        .await?
        .unwrap()?;
    let response = Packet::decode(&message.into_data())?;
    assert_eq!(response.header.id, id);
    Ok(response)
}

#[tokio::test]
async fn download_admission_obeys_session_scope_and_survives_reconnect() -> Result<()> {
    let root = tempfile::tempdir()?;
    let root = canonical_path(root.path())?;
    let data = root.join("private");
    let web = root.join("web");
    let dest = root.join("writable");
    let readonly = dest.join("readonly");
    for path in [&data, &web, &readonly] {
        std::fs::create_dir_all(path)?;
    }
    let mut keys = Credentials::load(&data)?;
    let owner_key = keys.add(
        "Download owner".into(),
        Access::Scoped {
            features: BTreeSet::from([Feature::OutboundHttp]),
            directories: vec![
                DirectoryGrant {
                    path: dest.clone(),
                    write: true,
                },
                DirectoryGrant {
                    path: readonly.clone(),
                    write: false,
                },
            ],
        },
    )?;
    let other_key = keys.add("Different owner".into(), Access::Full)?;
    let blocked_key = keys.add(
        "File-only".into(),
        Access::Scoped {
            features: BTreeSet::new(),
            directories: vec![DirectoryGrant {
                path: dest.clone(),
                write: true,
            }],
        },
    )?;
    keys.save(&data)?;
    let host = server::App::new(
        Config {
            data_dir: data.clone(),
            settings: Settings {
                web_root: web,
                bind_address: Some("127.0.0.1".parse()?),
                port: 0,
                allowed_origins: String::new(),
            },
        },
        Credentials::load(&data)?,
    )?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let cancel = CancellationToken::new();
    let serving = tokio::spawn(server::serve(listener, host, cancel.clone()));
    let client = reqwest::Client::builder().no_proxy().build()?;
    async fn login(
        client: &reqwest::Client,
        addr: std::net::SocketAddr,
        secret: &str,
    ) -> Result<String> {
        let value: Value = client
            .post(format!("http://{addr}/api/web-ui/login"))
            .json(&json!({"secret":secret,"protocolVersion":wire::VERSION}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(value["sessionToken"].as_str().unwrap().into())
    }
    let mut owner = authenticated_socket(addr, &login(&client, addr, &owner_key).await?).await?;
    let mut other = authenticated_socket(addr, &login(&client, addr, &other_key).await?).await?;
    let mut blocked =
        authenticated_socket(addr, &login(&client, addr, &blocked_key).await?).await?;
    let request = |directory: &Path, id: &str, url: &str| {
        json!({
            "requestId": id, "startImmediately": false,
            "target": {"endpoint":{"kind":"local"},"directory":directory,"file_name":"sample.zip"},
            "source": {"url":url,"cookie":"auth=fake-cookie"}
        })
    };
    let input = request(&dest, "req-a", "https://example.org/file?token=fake-token");
    download_command(&mut blocked, 1, "GET", "", Value::Null, 403).await?;
    download_command(
        &mut owner,
        1,
        "POST",
        "",
        request(&readonly, "ro", "https://example.org/file"),
        403,
    )
    .await?;
    download_command(
        &mut owner,
        2,
        "POST",
        "",
        request(&dest, "blocked-source", "http://127.0.0.1/file"),
        400,
    )
    .await?;
    let first = download_command(&mut owner, 3, "POST", "", input.clone(), 200).await?;
    let id = first["id"].as_str().unwrap();
    assert_eq!(first["progress"]["state"], "waiting_to_start");
    assert_eq!(
        download_command(&mut owner, 4, "POST", "", input.clone(), 200).await?,
        first
    );
    download_command(
        &mut owner,
        5,
        "POST",
        "",
        request(&dest, "req-a", "https://example.org/different"),
        409,
    )
    .await?;
    let task = format!("/{id}");
    download_command(&mut other, 1, "GET", &task, Value::Null, 404).await?;
    download_command(
        &mut other,
        2,
        "POST",
        &format!("{task}/cancel"),
        Value::Null,
        404,
    )
    .await?;
    assert_eq!(
        download_command(&mut other, 3, "GET", "", Value::Null, 200).await?["tasks"],
        json!([])
    );
    owner.close(None).await?;

    let mut owner = authenticated_socket(addr, &login(&client, addr, &owner_key).await?).await?;
    assert_eq!(
        download_command(&mut owner, 1, "POST", "", input, 200).await?,
        first
    );
    download_command(
        &mut owner,
        2,
        "POST",
        "",
        request(&dest, "req-b", "https://example.org/file"),
        200,
    )
    .await?;
    let page = download_command(&mut owner, 3, "GET", "?limit=1", Value::Null, 200).await?;
    let after = page["nextAfter"].as_str().unwrap();
    let next = download_command(
        &mut owner,
        4,
        "GET",
        &format!("?limit=1&after={after}"),
        Value::Null,
        200,
    )
    .await?;
    assert_ne!(page["tasks"][0]["id"], next["tasks"][0]["id"]);
    assert!(next["nextAfter"].is_null());
    assert_eq!(
        download_command(
            &mut owner,
            5,
            "POST",
            &format!("{task}/cancel"),
            Value::Null,
            200
        )
        .await?["progress"]["state"],
        "cancelled"
    );
    assert!(!data.join("downloads").join(id).join("source.bin").exists());
    assert!(!dest.join("sample.zip").exists());
    owner.close(None).await?;
    other.close(None).await?;
    blocked.close(None).await?;
    cancel.cancel();
    serving.await??;
    Ok(())
}

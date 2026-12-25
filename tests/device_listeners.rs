use anyhow::{Context, Result};
use folderspan_headless::{
    access::{Access, Credentials, Feature},
    config::{Config, Settings},
    server, tls_client,
    wire::{self, Packet},
};
use futures_util::{SinkExt, StreamExt};
use reqwest::Client;
use serde_json::{Value, json};
use std::{net::SocketAddr, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};
use tokio_util::sync::CancellationToken;

struct Browser {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    id: i64,
    token: String,
}

impl Browser {
    async fn login(client: &Client, addr: SocketAddr, secret: &str) -> Result<Self> {
        let login: Value = client
            .post(format!("http://{addr}/api/web-ui/login"))
            .json(&json!({"secret":secret,"protocolVersion":wire::VERSION}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let token = login["sessionToken"]
            .as_str()
            .context("missing session")?
            .to_owned();
        let (socket, _) = connect_async(format!("ws://{addr}/api/web-ui/socket")).await?;
        let mut browser = Self {
            socket,
            id: 0,
            token,
        };
        let mut auth = Packet::new("auth");
        auth.header.token = browser.token.clone();
        browser.send(auth).await?;
        assert_eq!(browser.receive().await?.header.kind, "authenticated");
        Ok(browser)
    }

    async fn send(&mut self, packet: Packet) -> Result<()> {
        self.socket
            .send(Message::Binary(packet.encode()?.into()))
            .await?;
        Ok(())
    }

    async fn receive(&mut self) -> Result<Packet> {
        let message = self
            .socket
            .next()
            .await
            .context("management socket closed")??;
        Packet::decode(&message.into_data())
    }

    async fn command(&mut self, method: &str, path: &str, body: Value) -> Result<Packet> {
        self.id += 1;
        let mut request = Packet::new("request");
        request.header.id = self.id;
        request.header.method = method.into();
        request.header.path = format!("/api/web-ui/platform/{path}");
        if !body.is_null() {
            request.body = serde_json::to_vec(&body)?;
        }
        self.send(request).await?;
        let response = self.receive().await?;
        assert_eq!(response.header.kind, "response");
        assert_eq!(response.header.id, self.id);
        Ok(response)
    }

    async fn register(&mut self, port: u16, callback: &str) -> Result<Packet> {
        let body = json!({"kind":"device","port":port,"callbackId":callback});
        self.command("POST", "listeners", body).await
    }

    async fn open(&mut self, port: u16, callback: &str) -> Result<String> {
        let response = self.register(port, callback).await?;
        assert_eq!(
            response.header.status, 200,
            "device registration {callback}"
        );
        let result: Value = serde_json::from_slice(&response.body)?;
        assert_eq!(result["httpsPort"], port);
        Ok(result["handle"]
            .as_str()
            .context("missing handle")?
            .to_owned())
    }

    async fn release(&mut self, handle: &str) -> Result<()> {
        let path = format!("resources?handle={handle}");
        let response = self.command("DELETE", &path, Value::Null).await?;
        assert_eq!(response.header.status, 200);
        Ok(())
    }

    async fn respond(&mut self, client: &Client, port: u16, callback: &str) -> Result<()> {
        for (scheme, target) in [("http", port), ("https", port + 2)] {
            let request = client
                .get(format!("{scheme}://127.0.0.1:{target}/probe"))
                .send();
            let respond = async {
                let event = self.receive().await?;
                assert_eq!(event.header.kind, "event");
                assert_eq!(event.header.event_type, "http-request");
                assert_eq!(event.header.handle, callback);
                assert!(event.header.requires_reply);
                let mut reply = Packet::new("reply");
                reply.header.id = event.header.id;
                reply.body =
                    serde_json::to_vec(&json!({"status":204,"headers":[],"contentLength":0}))?;
                self.send(reply).await?;
                let path = format!(
                    "listeners/body?handle={}",
                    std::str::from_utf8(&event.body)?
                );
                let done = self.command("POST", &path, Value::Null).await?;
                assert_eq!(done.header.status, 200);
                Ok::<_, anyhow::Error>(())
            };
            let (response, ()) = tokio::try_join!(async { Ok(request.await?) }, respond)?;
            assert_eq!(response.status(), 204);
        }
        Ok(())
    }
}

async fn available_ports() -> Result<(TcpListener, TcpListener)> {
    for _ in 0..32 {
        let main = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = main.local_addr()?.port();
        if port > 2
            && let Some(other) = port.checked_add(2)
            && let Ok(approval) = TcpListener::bind(("127.0.0.1", other)).await
            && let Ok(_cross) = TcpListener::bind(("127.0.0.1", port - 2)).await
        {
            return Ok((main, approval));
        }
    }
    anyhow::bail!("no free device and approval port pair")
}

#[tokio::test]
async fn device_listener_follows_first_active_registration() -> Result<()> {
    let root = tempfile::tempdir()?;
    let data = root.path().join("data");
    let web = root.path().join("web");
    std::fs::create_dir(&data)?;
    std::fs::create_dir(&web)?;
    let mut keys = Credentials::load(&data)?;
    let full = keys.add("Full".into(), Access::Full)?;
    let scoped = keys.add(
        "Storage".into(),
        Access::Scoped {
            features: [Feature::Storage].into(),
            directories: vec![],
        },
    )?;
    let config = Config {
        data_dir: data,
        settings: Settings {
            web_root: web,
            bind_address: Some("127.0.0.1".parse()?),
            port: 0,
            allowed_origins: String::new(),
        },
    };
    let app = server::App::new(config, keys)?;
    let tls = tls_client::fingerprint_config(Some(&app.identity.fingerprint))?;
    let client = Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .use_preconfigured_tls(tls)
        .build()?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let cancel = CancellationToken::new();
    let serving = tokio::spawn(server::serve(listener, app.clone(), cancel.clone()));
    timeout(Duration::from_secs(10), async {
        let mut first = Browser::login(&client, addr, &full).await?;
        let mut second = Browser::login(&client, addr, &full).await?;
        let mut denied = Browser::login(&client, addr, &scoped).await?;
        let (main, approval) = available_ports().await?;
        let port = main.local_addr()?.port();
        assert_eq!(first.register(port, "blocked").await?.header.status, 409);
        drop(main);
        let blocked = first.register(port, "blocked-approval").await?;
        assert_eq!(blocked.header.status, 409);
        drop(approval);

        let primary = first.open(port, "first").await?;
        let incompatible =
            json!({"kind":"device","port":port,"callbackId":"local","lanAccess":false});
        let rejected = second.command("POST", "listeners", incompatible).await?;
        assert_eq!(rejected.header.status, 409);

        // The new approval port overlaps the first listener's main port.
        let cross = second.register(port - 2, "cross").await?;
        assert_eq!(cross.header.status, 409);
        drop(TcpListener::bind(("127.0.0.1", port - 2)).await?);
        first.respond(&client, port, "first").await?;

        let backup = second.open(port, "second").await?;
        assert_ne!(primary, backup);
        let share = json!({"kind":"link-share","port":port,"callbackId":"share"});
        let conflict = second.command("POST", "listeners", share).await?;
        assert!(conflict.header.status >= 400);
        assert_eq!(denied.register(port, "denied").await?.header.status, 403);

        second.release(&primary).await?;
        first.respond(&client, port, "first").await?;
        // A duplicate callback would precede the DELETE response on the standby socket.
        second.release(&backup).await?;
        first.respond(&client, port, "first").await?;

        let next = second.open(port, "next").await?;
        app.release(&first.token);
        second.respond(&client, port, "next").await?;
        second.release(&next).await?;

        // A fresh registration alone could reuse a leaked listener.
        for target in [port, port + 2] {
            drop(TcpListener::bind(("127.0.0.1", target)).await?);
        }
        let reopened = second.open(port, "reopened").await?;
        second.respond(&client, port, "reopened").await?;
        second.release(&reopened).await?;
        cancel.cancel();
        serving.await??;
        Ok(())
    })
    .await?
}

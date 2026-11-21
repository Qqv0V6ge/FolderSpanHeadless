use crate::management::{
    reply::{PlatformFailure, Reply, ResourceUnavailable},
    session::Session,
};
use anyhow::{Context, Result, ensure};
use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, time::Duration};
use tokio::{net::TcpStream, sync::Mutex, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{
        Message,
        client::IntoClientRequest,
        handshake::client::Request,
        http::{HeaderName, HeaderValue},
        protocol::WebSocketConfig,
    },
};
use tokio_util::sync::CancellationToken;

pub(crate) const GATEWAY: &str = "wss://api.folderspan.com/api/v1/webrtc/ws";
const HOST: &str = "api.folderspan.com";
const ORIGIN: &str = "https://api.folderspan.com";
const HEADERS: [&str; 8] = [
    "Authorization",
    "X-Device-Key",
    "X-App-Key",
    "X-Timestamp",
    "X-Nonce",
    "X-Signature",
    "Host",
    "Origin",
];
const MAX_FRAME_BYTES: usize = 64 * 1024;
const CONNECT_AND_WRITE_TIMEOUT: Duration = Duration::from_secs(8);
const READ_TIMEOUT: Duration = Duration::from_secs(15);
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Open {
    gateway_url: String,
    headers: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    text: String,
}

struct Channel {
    read: Mutex<SplitStream<Socket>>,
    write: Mutex<SplitSink<Socket, Message>>,
    cancel: CancellationToken,
}

fn checked_request(input: Open) -> Result<Request> {
    ensure!(
        input.gateway_url == GATEWAY,
        "unsupported official signaling gateway"
    );
    ensure!(
        input.headers.len() == HEADERS.len()
            && HEADERS.iter().all(|name| input.headers.contains_key(*name))
            && input.headers.values().all(|value| {
                !value.trim().is_empty()
                    && value.len() <= 8192
                    && !value.chars().any(char::is_control)
            }),
        "invalid official signaling headers"
    );
    ensure!(
        input.headers["Host"] == HOST
            && input.headers["Origin"] == ORIGIN
            && input.headers["Authorization"].starts_with("Bearer "),
        "invalid official signaling origin or authorization"
    );
    let mut request = GATEWAY.into_client_request().map_err(|_| PlatformFailure)?;
    for (name, value) in input.headers {
        request.headers_mut().insert(
            HeaderName::from_bytes(name.as_bytes())?,
            HeaderValue::from_str(&value)?,
        );
    }
    Ok(request)
}

fn own_channel(session: &Session, socket: Socket) -> Result<String> {
    let (write, read) = socket.split();
    let cancel = CancellationToken::new();
    let close = cancel.clone();
    session.own_with_close(
        Channel {
            read: Mutex::new(read),
            write: Mutex::new(write),
            cancel,
        },
        move || close.cancel(),
    )
}

async fn read_text(channel: &Channel) -> Result<Option<String>, PlatformFailure> {
    let mut stream = channel.read.lock().await;
    while let Some(message) = stream.next().await {
        match message.map_err(|_| PlatformFailure)? {
            Message::Text(text) => return Ok(Some(text.to_string())),
            Message::Close(_) | Message::Binary(_) => break,
            _ => {}
        }
    }
    Ok(None)
}

pub(crate) async fn handle(
    method: &str,
    operation: &str,
    query: &str,
    body: &[u8],
    session: &Session,
) -> Result<Reply> {
    match (method, operation) {
        ("POST", "open") => {
            let request = checked_request(serde_json::from_slice(body)?)?;
            let config = WebSocketConfig::default()
                .max_frame_size(Some(MAX_FRAME_BYTES))
                .max_message_size(Some(MAX_FRAME_BYTES))
                .write_buffer_size(0)
                .max_write_buffer_size(2 * MAX_FRAME_BYTES);
            let (socket, _) = timeout(
                CONNECT_AND_WRITE_TIMEOUT,
                connect_async_with_config(request, Some(config), false),
            )
            .await
            .map_err(|_| PlatformFailure)?
            .map_err(|_| PlatformFailure)?;
            Ok(Reply::json(json!({"id": own_channel(session, socket)?})))
        }
        ("GET", "read") | ("POST", "write") => {
            let query = crate::management::wire::query(query);
            let id = query
                .get("handle")
                .context("official signaling handle required")?;
            let channel = session.resource::<Channel>(id)?;
            if operation == "read" {
                let result = tokio::select! {
                    biased;
                    _ = channel.cancel.cancelled() => return Err(ResourceUnavailable("official signaling closed").into()),
                    result = timeout(READ_TIMEOUT, read_text(&channel)) => result,
                };
                let text = result.unwrap_or_else(|_| Ok(Some(String::new())));
                if !matches!(text, Ok(Some(_))) {
                    session.release(id);
                }
                Ok(Reply::json(text?))
            } else {
                let frame: Frame = serde_json::from_slice(body)?;
                ensure!(
                    (1..=MAX_FRAME_BYTES).contains(&frame.text.len()),
                    "invalid official signaling frame size"
                );
                let write = async {
                    channel
                        .write
                        .lock()
                        .await
                        .send(Message::Text(frame.text.into()))
                        .await
                };
                let result = tokio::select! {
                    biased;
                    _ = channel.cancel.cancelled() => return Err(ResourceUnavailable("official signaling closed").into()),
                    result = timeout(CONNECT_AND_WRITE_TIMEOUT, write) => result,
                };
                if !matches!(result, Ok(Ok(()))) {
                    session.release(id);
                    return Err(PlatformFailure.into());
                }
                Ok(Reply::json(true))
            }
        }
        _ => Ok(Reply::error(
            404,
            "not_found",
            "unknown official signaling operation",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, connect_async};

    fn open_request() -> Open {
        let mut headers = HEADERS
            .into_iter()
            .map(|name| (name.to_owned(), "fixture".to_owned()))
            .collect::<BTreeMap<_, _>>();
        headers.insert("Authorization".into(), "Bearer fixture".into());
        headers.insert("Host".into(), HOST.into());
        headers.insert("Origin".into(), ORIGIN.into());
        Open {
            gateway_url: GATEWAY.to_owned(),
            headers,
        }
    }

    #[test]
    fn forwards_only_the_official_gateway_and_expected_headers() {
        let request = checked_request(open_request()).unwrap();
        assert_eq!(request.uri().to_string(), GATEWAY);
        assert_eq!(request.headers()["Authorization"], "Bearer fixture");
        assert_eq!(request.headers()["Origin"], ORIGIN);
        for (header, value) in [
            ("Host", "other.example"),
            ("Origin", "https://other.example"),
            ("Authorization", "Basic fixture"),
            ("X-Nonce", "invalid\r\nheader"),
            ("Cookie", "extra=header"),
        ] {
            let mut input = open_request();
            input.headers.insert(header.into(), value.into());
            assert!(checked_request(input).is_err());
        }
        let mut input = open_request();
        input.gateway_url.push_str("?extra=1");
        assert!(checked_request(input).is_err());
    }

    #[tokio::test]
    async fn relays_text_and_releases_pending_reads_on_session_close() {
        timeout(Duration::from_secs(5), async {
            let root = tempfile::tempdir().unwrap();
            let owner = Session::new(root.path()).unwrap();
            let other = Session::new(root.path()).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("ws://{}", listener.local_addr().unwrap());
            let (client, mut peer) = tokio::join!(connect_async(url), async {
                let (stream, _) = listener.accept().await.unwrap();
                accept_async(stream).await.unwrap()
            });
            let id = own_channel(&owner, client.unwrap().0).unwrap();
            let query = format!("handle={id}");
            assert!(handle("GET", "read", &query, b"", &other).await.is_err());
            let large_frame =
                serde_json::to_vec(&json!({"text":"x".repeat(MAX_FRAME_BYTES + 1)})).unwrap();
            assert!(
                handle("POST", "write", &query, &large_frame, &owner)
                    .await
                    .is_err()
            );

            let mut read = Box::pin(handle("GET", "read", &query, b"", &owner));
            assert!(futures_util::poll!(&mut read).is_pending());
            let response = handle("POST", "write", &query, br#"{"text":"offer"}"#, &owner)
                .await
                .unwrap();
            assert_eq!(response.body, b"true");
            assert_eq!(
                peer.next().await.unwrap().unwrap().into_text().unwrap(),
                "offer"
            );
            peer.send(Message::Text("answer".into())).await.unwrap();
            assert_eq!(read.await.unwrap().body, br#""answer""#);

            let mut read = Box::pin(handle("GET", "read", &query, b"", &owner));
            assert!(futures_util::poll!(&mut read).is_pending());
            owner.close_wait().await;
            assert!(read.await.unwrap_err().is::<ResourceUnavailable>());
            assert!(!matches!(peer.next().await, Some(Ok(Message::Text(_)))));
        })
        .await
        .expect("official signaling fixture timed out");
    }
}

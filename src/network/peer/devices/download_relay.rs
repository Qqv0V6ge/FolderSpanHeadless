use super::{connect_device_tls, own_tls_channel};
use crate::{
    management::{
        reply::{Reply, ResourceUnavailable},
        session::Session,
        wire,
    },
    runtime::access::Feature,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::ErrorKind,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf},
    sync::{Mutex, watch},
    time::timeout,
};
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_util::sync::CancellationToken;

pub(crate) const PATH: &str = "/api/web-ui/platform/devices/download-relay";
const CHUNK_BYTES: usize = 16 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
const READ_POLL: Duration = Duration::from_millis(250);
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSED: ResourceUnavailable = ResourceUnavailable("download device relay is closed");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    fingerprint: String,
}

#[derive(Serialize)]
struct Bound {
    handle: String,
    fingerprint: String,
}

enum Binding {
    Pending,
    Ready(Bound),
    Failed,
}

struct Lifecycle {
    cancel: CancellationToken,
    channel: std::sync::Mutex<Option<String>>,
}

impl Lifecycle {
    fn close(&self, owner: &Weak<Session>) {
        self.cancel.cancel();
        let channel = self.channel.lock().unwrap().take();
        if let (Some(owner), Some(handle)) = (owner.upgrade(), channel) {
            owner.release(&handle);
        }
    }
}

struct Relay {
    read: Mutex<ReadHalf<DuplexStream>>,
    write: Mutex<WriteHalf<DuplexStream>>,
    binding: watch::Receiver<Binding>,
    lifecycle: Arc<Lifecycle>,
}

impl Relay {
    fn open(input: Open, session: &Arc<Session>) -> Result<Reply> {
        ensure!(
            input.fingerprint.len() == 64
                && input.fingerprint.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid relay fingerprint"
        );
        let lifecycle = Arc::new(Lifecycle {
            cancel: session.cancel.child_token(),
            channel: std::sync::Mutex::new(None),
        });
        let owner = Arc::downgrade(session);
        let (client, carrier) = tokio::io::duplex(CHUNK_BYTES);
        let (read, write) = tokio::io::split(carrier);
        let (result, binding) = watch::channel(Binding::Pending);
        let task = tokio::spawn({
            let lifecycle = lifecycle.clone();
            let owner = owner.clone();
            async move {
                let bound = bind_channel(client, input.fingerprint, owner, &lifecycle).await;
                result.send_replace(match bound {
                    Ok(bound) => Binding::Ready(bound),
                    Err(_) => {
                        lifecycle.cancel.cancel();
                        Binding::Failed
                    }
                });
            }
        });
        let close = lifecycle.clone();
        let relay_handle = session.own_with_wait(
            Self {
                read: Mutex::new(read),
                write: Mutex::new(write),
                binding,
                lifecycle,
            },
            move || close.close(&owner),
            task,
        )?;
        Ok(Reply::json(json!({"relayHandle":relay_handle})))
    }

    async fn bound(&self) -> Result<Reply> {
        let mut binding = self.binding.clone();
        let changed = tokio::select! {
            biased;
            _ = self.lifecycle.cancel.cancelled() => return Err(CLOSED.into()),
            binding = binding.wait_for(|state| !matches!(state, Binding::Pending)) => binding,
        };
        match &*changed.map_err(|_| CLOSED)? {
            Binding::Ready(bound) => Ok(Reply::json(bound)),
            _ => Err(CLOSED.into()),
        }
    }

    async fn read(&self) -> Result<Reply> {
        let mut reader = self
            .read
            .try_lock()
            .map_err(|_| ResourceUnavailable("download device relay already has a reader"))?;
        let cancel = &self.lifecycle.cancel;
        let guard = cancel.clone().drop_guard();
        let mut bytes = vec![0; CHUNK_BYTES];
        let count = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CLOSED.into()),
            result = timeout(READ_POLL, reader.read(&mut bytes)) => result,
        };
        let reply = match count {
            Ok(Ok(n)) if n > 0 => {
                bytes.truncate(n);
                Reply::bytes(bytes)
            }
            Err(_) => no_content(),
            _ => return Err(CLOSED.into()),
        };
        guard.disarm();
        Ok(reply)
    }

    async fn write(&self, bytes: &[u8]) -> Result<Reply> {
        ensure!(
            (1..=CHUNK_BYTES).contains(&bytes.len()),
            "invalid download device relay chunk size"
        );
        let mut writer = self
            .write
            .try_lock()
            .map_err(|_| ResourceUnavailable("download device relay already has a writer"))?;
        let cancel = &self.lifecycle.cancel;
        // A cancelled write may have delivered only a prefix. Close the TLS stream on interruption.
        let guard = cancel.clone().drop_guard();
        tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(CLOSED.into()),
            result = timeout(WRITE_TIMEOUT, writer.write_all(bytes)) => {
                result.map_err(|_| CLOSED)?.map_err(|_| CLOSED)?;
            }
        }
        guard.disarm();
        Ok(no_content())
    }
}

async fn bind_channel(
    client: DuplexStream,
    fingerprint: String,
    owner: Weak<Session>,
    lifecycle: &Lifecycle,
) -> Result<Bound> {
    let name = ServerName::try_from("localhost")?;
    let (stream, fingerprint) = tokio::select! {
        biased;
        _ = lifecycle.cancel.cancelled() => return Err(CLOSED.into()),
        result = timeout(HANDSHAKE_TIMEOUT, connect_device_tls(client, name, Some(&fingerprint))) => {
            result??
        }
    };
    let session = owner.upgrade().context(CLOSED)?;
    let mut channel = lifecycle.channel.lock().unwrap();
    ensure!(
        !lifecycle.cancel.is_cancelled() && !session.expired(),
        CLOSED
    );
    let (handle, _) = own_tls_channel(
        &session,
        stream.into(),
        Some(fingerprint.clone()),
        lifecycle.cancel.clone(),
        || {},
    )?;
    *channel = Some(handle.clone());
    Ok(Bound {
        handle,
        fingerprint,
    })
}

fn no_content() -> Reply {
    let mut reply = Reply::bytes(Vec::new());
    reply.status = 204;
    reply
}

pub(crate) async fn handle(
    method: &str,
    raw: &str,
    body: Vec<u8>,
    session: &Arc<Session>,
    allows_credentials: bool,
) -> Result<Reply> {
    ensure!(
        allows_credentials,
        std::io::Error::from(ErrorKind::PermissionDenied)
    );
    session.access.require(Feature::Devices)?;
    session.access.require(Feature::OutboundHttp)?;
    ensure!(!session.expired(), CLOSED);
    let query = wire::query(raw.split_once('?').map_or("", |(_, query)| query));
    if method == "POST" {
        ensure!(query.is_empty() && body.len() <= 128, "invalid relay open");
        return Relay::open(serde_json::from_slice(&body)?, session);
    }
    let handle = query.get("handle").context("relay handle required")?;
    let relay = session.resource::<Relay>(handle).map_err(|_| CLOSED)?;
    match (method, query.get("operation").map(String::as_str)) {
        ("GET", Some("bind")) if body.is_empty() && query.len() == 2 => relay.bound().await,
        ("GET", Some("read")) if body.is_empty() && query.len() == 2 => relay.read().await,
        ("PUT", Some("write")) if query.len() == 2 => relay.write(&body).await,
        ("DELETE", None) if body.is_empty() && query.len() == 1 => {
            session.release_wait(handle).await;
            Ok(no_content())
        }
        _ => anyhow::bail!("invalid download device relay operation"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        network::{
            peer::devices::{ALPN, Channel},
            tls::Identity,
        },
        runtime::access::Access,
    };
    use serde_json::Value;
    use std::collections::BTreeSet;
    use tokio_rustls::TlsAcceptor;

    fn opened_body(pin: &str) -> Vec<u8> {
        serde_json::to_vec(&json!({"fingerprint":pin})).unwrap()
    }

    async fn open(session: &Arc<Session>, pin: &str) -> Result<String> {
        let reply = handle("POST", PATH, opened_body(pin), session, true).await?;
        let body: Value = serde_json::from_slice(&reply.body)?;
        Ok(body["relayHandle"].as_str().unwrap().to_owned())
    }

    fn operation_path(handle: &str, operation: &str) -> String {
        format!("{PATH}?handle={handle}&operation={operation}")
    }

    async fn pump(carrier: DuplexStream, session: Arc<Session>, relay_handle: &str) -> Result<()> {
        let (mut read, mut write) = tokio::io::split(carrier);
        let to_peer = operation_path(relay_handle, "read");
        let from_peer = operation_path(relay_handle, "write");
        tokio::try_join!(
            async {
                loop {
                    let reply = match handle("GET", &to_peer, vec![], &session, true).await {
                        Ok(reply) => reply,
                        Err(error) => return Err::<(), _>(error),
                    };
                    if reply.status == 200 {
                        assert!((1..=CHUNK_BYTES).contains(&reply.body.len()));
                        write.write_all(&reply.body).await?;
                    } else {
                        assert_eq!(reply.status, 204);
                    }
                }
            },
            async {
                let mut chunk = [0; CHUNK_BYTES];
                loop {
                    let n = read.read(&mut chunk).await?;
                    if n == 0 {
                        return Ok::<_, anyhow::Error>(());
                    }
                    let reply =
                        handle("PUT", &from_peer, chunk[..n].to_vec(), &session, true).await?;
                    assert_eq!(reply.status, 204);
                }
            }
        )?;
        Ok(())
    }

    #[tokio::test]
    async fn relay_bind_checks_identity_and_closes_owned_channel() -> Result<()> {
        let root = tempfile::tempdir()?;
        let identity = Identity::load(root.path())?;
        let session = Session::new(root.path())?;
        let other_session = Session::new(root.path())?;
        let relay_handle = open(&session, &identity.fingerprint.to_ascii_lowercase()).await?;
        let read_path = operation_path(&relay_handle, "read");
        let reply = handle("GET", &read_path, vec![], &session, true).await?;
        assert_eq!(reply.status, 200);
        assert!((1..=CHUNK_BYTES).contains(&reply.body.len()));
        let idle = handle("GET", &read_path, vec![], &session, true).await?;
        assert_eq!(idle.status, 204);
        assert!(idle.body.is_empty());

        let bind_path = operation_path(&relay_handle, "bind");
        assert!(
            handle("GET", &bind_path, vec![], &other_session, true)
                .await
                .is_err()
        );
        let mut server_tls = (*identity.server).clone();
        server_tls.alpn_protocols = vec![ALPN.to_vec()];
        let acceptor = TlsAcceptor::from(Arc::new(server_tls));
        let (mut carrier, peer) = tokio::io::duplex(CHUNK_BYTES);
        carrier.write_all(&reply.body).await?;
        let payload = [42; CHUNK_BYTES + 29];
        let browser = tokio::spawn({
            let session = session.clone();
            let relay_handle = relay_handle.clone();
            async move { pump(carrier, session, &relay_handle).await }
        });
        let native = tokio::spawn(async move {
            let mut peer = acceptor.accept(peer).await?;
            assert_eq!(peer.get_ref().1.alpn_protocol(), Some(ALPN));
            let mut received = [0; CHUNK_BYTES + 29];
            peer.read_exact(&mut received).await?;
            assert_eq!(received, payload);
            peer.write_all(&received).await?;
            peer.flush().await?;
            Ok::<_, std::io::Error>(peer)
        });

        let bound = handle("GET", &bind_path, vec![], &session, true).await?;
        let repeat = handle("GET", &bind_path, vec![], &session, true).await?;
        assert_eq!(bound.body, repeat.body);
        let connected: Value = serde_json::from_slice(&bound.body)?;
        assert_eq!(connected["fingerprint"], identity.fingerprint);
        let channel_handle = connected["handle"].as_str().unwrap();
        let channel = session.resource::<Channel>(channel_handle)?;
        assert_eq!(
            channel.download_peer.as_deref(),
            Some(identity.fingerprint.as_str())
        );
        timeout(Duration::from_secs(5), async {
            let mut writer = channel.write.lock().await;
            writer.write_all(&payload).await?;
            writer.flush().await?;
            let mut received = [0; CHUNK_BYTES + 29];
            channel.read.lock().await.read_exact(&mut received).await?;
            assert_eq!(received, payload);
            Ok::<_, std::io::Error>(())
        })
        .await??;
        let peer = native.await??;
        let reply = handle(
            "DELETE",
            &format!("{PATH}?handle={relay_handle}"),
            vec![],
            &session,
            true,
        )
        .await?;
        assert_eq!(reply.status, 204);
        assert!(channel.cancel.is_cancelled());
        assert!(session.resource::<Channel>(channel_handle).is_err());
        assert!(
            handle("GET", &read_path, vec![], &session, true)
                .await
                .is_err()
        );
        assert!(timeout(Duration::from_secs(5), browser).await??.is_err());
        drop(peer);
        Ok(())
    }

    #[tokio::test]
    async fn relay_rejects_invalid_carrier_and_permissions() -> Result<()> {
        let root = tempfile::tempdir()?;
        let session = Session::new(root.path())?;
        let pin = "0".repeat(64);
        for feature in [Feature::Devices, Feature::OutboundHttp] {
            let limited = Session::with_access(
                root.path(),
                Access::Scoped {
                    features: BTreeSet::from([feature]),
                    directories: vec![],
                },
                None,
            )?;
            let error = handle("POST", PATH, opened_body(&pin), &limited, true)
                .await
                .unwrap_err();
            assert_eq!(Reply::from_error(error).status, 403);
        }
        let error = handle("POST", PATH, opened_body(&pin), &session, false)
            .await
            .unwrap_err();
        assert_eq!(Reply::from_error(error).status, 403);
        assert!(open(&session, &format!(" {pin}")).await.is_err());
        assert!(
            handle(
                "POST",
                PATH,
                serde_json::to_vec(&json!({"fingerprint":pin,"host":"localhost"}))?,
                &session,
                true,
            )
            .await
            .is_err()
        );
        let relay_handle = open(&session, &pin).await?;
        let write_path = operation_path(&relay_handle, "write");
        for body in [vec![], vec![0; CHUNK_BYTES + 1]] {
            assert!(
                handle("PUT", &write_path, body, &session, true)
                    .await
                    .is_err()
            );
        }
        // These are accepted as carrier bytes only. They cannot serve as a publication receipt.
        let plaintext = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
        assert_eq!(
            handle("PUT", &write_path, plaintext, &session, true)
                .await?
                .status,
            204
        );
        let bind_path = operation_path(&relay_handle, "bind");
        assert!(
            timeout(
                Duration::from_secs(5),
                handle("GET", &bind_path, vec![], &session, true)
            )
            .await?
            .is_err()
        );
        session.close_wait().await;
        Ok(())
    }

    #[tokio::test]
    async fn relay_bind_refuses_wrong_certificate_or_alpn() -> Result<()> {
        let root = tempfile::tempdir()?;
        let identity = Identity::load(root.path())?;
        let wrong_pin = "0".repeat(64);
        assert_ne!(wrong_pin, identity.fingerprint);
        for (pin, alpn) in [
            (wrong_pin.as_str(), ALPN),
            (identity.fingerprint.as_str(), b"http/1.1"),
        ] {
            let session = Session::new(root.path())?;
            let handle_id = open(&session, pin).await?;
            let (carrier, peer) = tokio::io::duplex(CHUNK_BYTES);
            let browser = tokio::spawn({
                let session = session.clone();
                let handle_id = handle_id.clone();
                async move { pump(carrier, session, &handle_id).await }
            });
            let mut server_tls = (*identity.server).clone();
            server_tls.alpn_protocols = vec![alpn.to_vec()];
            let acceptor = TlsAcceptor::from(Arc::new(server_tls));
            let native = tokio::spawn(async move { acceptor.accept(peer).await });
            let bind_path = operation_path(&handle_id, "bind");
            let error = timeout(
                Duration::from_secs(5),
                handle("GET", &bind_path, vec![], &session, true),
            )
            .await?
            .unwrap_err();
            assert_eq!(Reply::from_error(error).status, 409);
            session.close_wait().await;
            assert!(timeout(Duration::from_secs(5), native).await??.is_err());
            let _ = timeout(Duration::from_secs(5), browser).await??;
        }
        Ok(())
    }
}

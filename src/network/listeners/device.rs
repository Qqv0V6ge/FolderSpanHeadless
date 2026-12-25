use super::{
    ALPN, Identity, Relay, Release, ResourceUnavailable, Session, approval_port, bind_public,
    http_connection, loopback, own_channel,
};
use anyhow::{Result, ensure};
use serde_json::json;
use std::{
    collections::{BTreeMap, btree_map::Entry},
    future::poll_fn,
    io::{Error, ErrorKind},
    net::SocketAddr,
    sync::{Arc, Mutex, Weak},
    task::Poll,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Notify, Semaphore},
    task::JoinSet,
    time::timeout,
};
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::CancellationToken;

#[derive(Default)]
pub(crate) struct DeviceListeners {
    ports: Mutex<BTreeMap<u16, Port>>,
}

// A fixed-length response may finish on the wire before the browser sends
// its final POST /body. Reclaim those session handles when the listener stops.
#[derive(Default)]
pub(super) struct Requests(Mutex<Vec<(String, CancellationToken)>>);

impl Requests {
    pub(super) fn track(&self, id: &str, cancel: &CancellationToken) {
        let mut requests = self.0.lock().unwrap();
        requests.retain(|(_, closed)| !closed.is_cancelled());
        requests.push((id.to_owned(), cancel.clone()));
    }

    fn release(&self, session: &Session) {
        let requests = std::mem::take(&mut *self.0.lock().unwrap());
        for (id, _) in requests {
            session.release(&id);
        }
    }
}

struct Port {
    main: TcpListener,
    approval: TcpListener,
    lan_access: bool,
    queue: Vec<Arc<Registration>>,
}

struct Registration {
    session: Weak<Session>,
    active: Notify,
    stop: CancellationToken,
}

impl DeviceListeners {
    pub(super) fn open(
        self: &Arc<Self>,
        session: &Arc<Session>,
        state: Relay,
        lan_access: bool,
        identity: &Identity,
    ) -> Result<String> {
        ensure!(!session.expired(), ResourceUnavailable("session closed"));
        let port = state.port;
        let registration = Arc::new(Registration {
            session: state.session.clone(),
            active: Notify::new(),
            stop: state.stop.clone(),
        });
        let mut tls = (*identity.server).clone();
        tls.alpn_protocols = vec![ALPN.to_vec()];
        let task = tokio::spawn(self.clone().serve(
            registration.clone(),
            state,
            TlsAcceptor::from(Arc::new(tls)),
            TlsAcceptor::from(identity.server.clone()),
        ));

        // Reserve the session resource before publishing the callback. Even a failed
        // reservation invokes close, so never enter Session under the port lock.
        let listeners = self.clone();
        let close = registration.clone();
        let id = session.own_with_cleanup(
            registration.stop.clone(),
            move || {
                listeners.remove(port, &close);
            },
            task,
        )?;
        if let Err(error) = self.insert(port, lan_access, registration) {
            session.release(&id);
            if error
                .downcast_ref::<Error>()
                .is_some_and(|io| io.kind() == ErrorKind::AddrInUse)
            {
                return Err(ResourceUnavailable("device listener port in use").into());
            }
            return Err(error);
        }
        Ok(id)
    }

    fn insert(&self, port: u16, lan_access: bool, registration: Arc<Registration>) -> Result<()> {
        let mut ports = self.ports.lock().unwrap();
        ensure!(
            !registration.stop.is_cancelled(),
            ResourceUnavailable("session closed")
        );
        let binding = match ports.entry(port) {
            Entry::Vacant(entry) => entry.insert(Port {
                main: bind_public(port)?,
                approval: bind_public(approval_port(port))?,
                lan_access,
                queue: Vec::new(),
            }),
            Entry::Occupied(entry) => {
                let binding = entry.into_mut();
                ensure!(
                    binding.lan_access == lan_access,
                    Error::from(ErrorKind::AddrInUse)
                );
                ensure!(
                    !binding
                        .queue
                        .iter()
                        .any(|r| r.session.ptr_eq(&registration.session)),
                    ResourceUnavailable("device listener already registered")
                );
                binding
            }
        };
        if binding.queue.is_empty() {
            registration.active.notify_one();
        }
        binding.queue.push(registration);
        Ok(())
    }

    fn remove(&self, port: u16, registration: &Arc<Registration>) {
        let mut ports = self.ports.lock().unwrap();
        registration.stop.cancel();
        let Some(binding) = ports.get_mut(&port) else {
            return;
        };
        let Some(index) = binding
            .queue
            .iter()
            .position(|r| Arc::ptr_eq(r, registration))
        else {
            return;
        };
        binding.queue.remove(index);
        if binding.queue.is_empty() {
            ports.remove(&port);
        } else if index == 0 {
            binding.queue[0].active.notify_one();
        }
    }

    // Only the head polls either socket. Keep both sockets in the table so the
    // final synchronous close also makes both ports immediately reusable.
    async fn accept(
        &self,
        port: u16,
        registration: &Registration,
        approval: bool,
    ) -> Option<(TcpStream, SocketAddr)> {
        loop {
            let result = poll_fn(|cx| {
                let Some(session) = registration.session.upgrade() else {
                    return Poll::Ready(None);
                };
                if session.expired() {
                    session.close();
                    return Poll::Ready(None);
                }
                let ports = self.ports.lock().unwrap();
                if registration.stop.is_cancelled() {
                    return Poll::Ready(None);
                }
                let Some(binding) = ports.get(&port) else {
                    return Poll::Ready(None);
                };
                let socket = if approval {
                    &binding.approval
                } else {
                    &binding.main
                };
                socket.poll_accept(cx).map(Some)
            })
            .await?;
            if let Ok(accepted) = result {
                return Some(accepted);
            }
            // A transient accept error must not revoke a registered listener.
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn serve(
        self: Arc<Self>,
        registration: Arc<Registration>,
        state: Relay,
        main: TlsAcceptor,
        approval: TlsAcceptor,
    ) {
        let stop = &registration.stop;
        tokio::select! {
            _ = stop.cancelled() => return self.remove(state.port, &registration),
            _ = registration.active.notified() => {}
        }
        let main_slots = Arc::new(Semaphore::new(96));
        let approval_slots = Arc::new(Semaphore::new(64));
        let mut clients = JoinSet::new();
        loop {
            let (accepted, is_approval) = tokio::select! {
                _ = stop.cancelled() => break,
                _ = clients.join_next(), if !clients.is_empty() => continue,
                result = self.accept(state.port, &registration, false) => (result, false),
                result = self.accept(state.port, &registration, true) => (result, true),
            };
            let Some((stream, peer)) = accepted else {
                break;
            };
            let (acceptor, slots) = if is_approval {
                (&approval, &approval_slots)
            } else {
                (&main, &main_slots)
            };
            let Ok(permit) = slots.clone().try_acquire_owned() else {
                continue;
            };
            let acceptor = acceptor.clone();
            let state = state.clone();
            let stop = state.stop.clone();
            clients.spawn(async move {
                let _permit = permit;
                tokio::select! {
                    biased;
                    _ = stop.cancelled() => {},
                    _ = connection(stream, peer, state, acceptor, is_approval) => {}
                }
            });
        }
        self.remove(state.port, &registration);
        clients.shutdown().await;
        if let (Some(session), Some(requests)) = (state.session.upgrade(), state.device_requests) {
            requests.release(&session);
        }
    }
}

async fn connection(
    stream: TcpStream,
    peer: SocketAddr,
    mut state: Relay,
    acceptor: TlsAcceptor,
    approval: bool,
) {
    if !approval {
        let mut first = [0u8; 1];
        if !matches!(
            timeout(Duration::from_secs(3), stream.peek(&mut first)).await,
            Ok(Ok(1))
        ) {
            return;
        }
        if first[0] != 22 {
            if loopback(peer.ip()) {
                http_connection(stream, state, "http", peer).await;
            }
            return;
        }
    }
    let Ok(Ok(stream)) = timeout(Duration::from_secs(30), acceptor.accept(stream)).await else {
        return;
    };
    if approval {
        state.limit = 64 * 1024;
        state.kind = "approval".into();
        state.port = approval_port(state.port);
        http_connection(stream, state, "https", peer).await;
        return;
    }
    if stream.get_ref().1.alpn_protocol() != Some(ALPN) || state.stop.is_cancelled() {
        return;
    }
    let Some(session) = state.session.upgrade() else {
        return;
    };
    if session.expired() {
        return;
    }
    if let Ok((id, channel)) = own_channel(&session, stream.into()) {
        let _release = Release {
            session: state.session,
            id: id.clone(),
            _permit: None,
            pending: None,
        };
        let event =
            serde_json::to_vec(&json!({"handle":id,"remoteHost":peer.ip().to_string()})).unwrap();
        if !state.stop.is_cancelled()
            && session
                .emit(&state.callback, "device-accepted", event, false)
                .is_ok()
        {
            channel.cancel.cancelled().await;
        }
    }
}

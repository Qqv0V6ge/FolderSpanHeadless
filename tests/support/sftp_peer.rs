use russh::{
    Channel, ChannelId,
    server::{self, Auth, ChannelOpenHandle},
};
use russh_sftp::protocol::*;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_util::sync::CancellationToken;
#[derive(Clone)]
pub struct Node {
    pub attrs: FileAttributes,
    pub bytes: Vec<u8>,
}
pub struct State {
    pub nodes: BTreeMap<String, Node>,
    pub operations: Vec<(String, String)>,
    pub passwords: usize,
    pub public_keys: usize,
}
pub struct Peer {
    pub port: u16,
    pub host: russh::keys::PublicKey,
    pub user_key: russh::keys::PrivateKey,
    pub state: Arc<Mutex<State>>,
    stop: CancellationToken,
    task: JoinHandle<()>,
    clients: Arc<Mutex<Vec<JoinHandle<()>>>>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
        for client in self.clients.lock().unwrap().drain(..) {
            client.abort();
        }
    }
}
fn attrs(kind: u32, size: usize) -> FileAttributes {
    FileAttributes {
        size: Some(size as u64),
        permissions: Some(kind | 0o755),
        mtime: Some(1_700_000_000),
        ..Default::default()
    }
}
fn success(id: u32) -> Status {
    Status {
        id,
        status_code: StatusCode::Ok,
        error_message: String::new(),
        language_tag: String::new(),
    }
}
fn normalize(path: &str) -> String {
    if path == "." {
        "/".into()
    } else {
        format!("/{}", path.trim_matches('/'))
    }
}
impl Peer {
    pub async fn start() -> Self {
        let key =
            russh::keys::PrivateKey::random(&mut rand10::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap();
        let user_key =
            russh::keys::PrivateKey::random(&mut rand10::rng(), russh::keys::Algorithm::Ed25519)
                .unwrap();
        let mut nodes = BTreeMap::new();
        for path in ["/", "/child", "/paged"] {
            nodes.insert(
                path.into(),
                Node {
                    attrs: attrs(0o040000, 0),
                    bytes: vec![],
                },
            );
        }
        for (path, data) in [
            (
                "/data.bin",
                (0..256)
                    .map(|i| i as u8)
                    .cycle()
                    .take(2 * 1024 * 1024)
                    .chain(b"tail".iter().copied())
                    .collect(),
            ),
            ("/中文 &.txt", b"unicode".to_vec()),
            ("/.hidden", b"hidden".to_vec()),
            ("/existing", b"keep".to_vec()),
            ("/slow", vec![1]),
        ] {
            nodes.insert(
                path.into(),
                Node {
                    attrs: attrs(0o100000, data.len()),
                    bytes: data,
                },
            );
        }
        for i in 0..300 {
            nodes.insert(
                format!("/paged/f{i:03}.txt"),
                Node {
                    attrs: attrs(0o100000, 0),
                    bytes: vec![],
                },
            );
        }
        nodes.insert(
            "/link".into(),
            Node {
                attrs: attrs(0o120000, 0),
                bytes: vec![],
            },
        );
        nodes.insert(
            "/special".into(),
            Node {
                attrs: attrs(0o010000, 0),
                bytes: vec![],
            },
        );
        let state = Arc::new(Mutex::new(State {
            nodes,
            operations: vec![],
            passwords: 0,
            public_keys: 0,
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let config = Arc::new(server::Config {
            keys: vec![key.clone()],
            auth_rejection_time: Duration::ZERO,
            auth_rejection_time_initial: Some(Duration::ZERO),
            ..Default::default()
        });
        let stop = CancellationToken::new();
        let cancel = stop.clone();
        let clients = Arc::new(Mutex::new(vec![]));
        let sessions = clients.clone();
        let data = state.clone();
        let user_public = user_key.public_key().clone();
        let task = tokio::spawn(async move {
            loop {
                let accepted =
                    tokio::select! {_=cancel.cancelled()=>break,next=listener.accept()=>next};
                let (socket, _) = accepted.unwrap();
                let handler = Ssh {
                    state: data.clone(),
                    allowed: user_public.clone(),
                    channels: HashMap::new(),
                    stop: cancel.clone(),
                };
                let conf = config.clone();
                sessions.lock().unwrap().push(tokio::spawn(async move {
                    if let Ok(session) = server::run_stream(conf, socket, handler).await {
                        let _ = session.await;
                    }
                }));
            }
        });
        Self {
            port,
            host: key.public_key().clone(),
            user_key,
            state,
            stop,
            task,
            clients,
        }
    }
    pub fn known_hosts(&self) -> String {
        format!(
            "[127.0.0.1]:{} {}",
            self.port,
            self.host.to_openssh().unwrap()
        )
    }
}
struct Ssh {
    state: Arc<Mutex<State>>,
    allowed: russh::keys::PublicKey,
    channels: HashMap<ChannelId, Channel<server::Msg>>,
    stop: CancellationToken,
}
impl server::Handler for Ssh {
    type Error = anyhow::Error;
    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        self.state.lock().unwrap().passwords += 1;
        Ok(if user == "alice" && password == "secret" {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }
    async fn auth_publickey(
        &mut self,
        user: &str,
        key: &russh::keys::PublicKey,
    ) -> Result<Auth, Self::Error> {
        self.state.lock().unwrap().public_keys += 1;
        Ok(
            if user == "alice" && key.key_data() == self.allowed.key_data() {
                Auth::Accept
            } else {
                Auth::reject()
            },
        )
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<server::Msg>,
        reply: ChannelOpenHandle,
        _: &mut server::Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }
    async fn subsystem_request(
        &mut self,
        id: ChannelId,
        name: &str,
        session: &mut server::Session,
    ) -> Result<(), Self::Error> {
        if name != "sftp" {
            session.channel_failure(id)?;
            return Ok(());
        }
        session.channel_success(id)?;
        let channel = self.channels.remove(&id).unwrap();
        russh_sftp::server::run(
            channel.into_stream(),
            Files {
                state: self.state.clone(),
                handles: HashMap::new(),
                directories: HashMap::new(),
                next: 0,
                stop: self.stop.clone(),
            },
        )
        .await;
        Ok(())
    }
}
struct Files {
    state: Arc<Mutex<State>>,
    handles: HashMap<String, String>,
    directories: HashMap<String, std::vec::IntoIter<File>>,
    next: u64,
    stop: CancellationToken,
}
impl Files {
    fn record(&self, op: &str, path: &str) {
        self.state
            .lock()
            .unwrap()
            .operations
            .push((op.into(), path.into()));
    }
    fn new_handle(&mut self, id: u32, path: String) -> Handle {
        self.next += 1;
        let handle = format!("h{}", self.next);
        self.handles.insert(handle.clone(), path);
        Handle { id, handle }
    }
}
impl russh_sftp::server::Handler for Files {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn init(&mut self, _: u32, _: HashMap<String, String>) -> Result<Version, StatusCode> {
        let mut version = Version::new();
        let mut supported = vec![];
        for value in [13u32, 0, 63, 0, 65536] {
            supported.extend(value.to_be_bytes());
        }
        supported.extend(9u32.to_be_bytes());
        supported.extend(b"copy-file");
        version
            .extensions
            .insert("supported".into(), String::from_utf8(supported).unwrap());
        Ok(version)
    }
    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        let path = normalize(&path);
        self.record("lstat", &path);
        self.state
            .lock()
            .unwrap()
            .nodes
            .get(&path)
            .map(|n| Attrs {
                id,
                attrs: n.attrs.clone(),
            })
            .ok_or(StatusCode::NoSuchFile)
    }
    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        self.lstat(id, path).await
    }
    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        Ok(Name {
            id,
            files: vec![File::dummy(normalize(&path))],
        })
    }
    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, StatusCode> {
        let path = normalize(&path);
        self.record("opendir", &path);
        let files = {
            let state = self.state.lock().unwrap();
            if !state
                .nodes
                .get(&path)
                .is_some_and(|n| n.attrs.file_type().is_dir())
            {
                return Err(StatusCode::NoSuchFile);
            }
            let prefix = if path == "/" {
                "/".into()
            } else {
                format!("{path}/")
            };
            let mut files = state
                .nodes
                .iter()
                .filter_map(|(path, node)| {
                    let name = path.strip_prefix(&prefix)?;
                    if name.is_empty() || name.contains('/') {
                        return None;
                    }
                    Some(File {
                        filename: name.into(),
                        longname: String::new(),
                        attrs: node.attrs.clone(),
                    })
                })
                .collect::<Vec<_>>();
            files.push(File {
                filename: "..".into(),
                longname: String::new(),
                attrs: attrs(0o040000, 0),
            });
            files
        };
        let handle = self.new_handle(id, path);
        self.directories
            .insert(handle.handle.clone(), files.into_iter());
        Ok(handle)
    }
    async fn readdir(&mut self, id: u32, handle: String) -> Result<Name, StatusCode> {
        let iterator = self
            .directories
            .get_mut(&handle)
            .ok_or(StatusCode::NoSuchFile)?;
        let files = iterator.by_ref().take(128).collect::<Vec<_>>();
        if files.is_empty() {
            Err(StatusCode::Eof)
        } else {
            Ok(Name { id, files })
        }
    }
    async fn open(
        &mut self,
        id: u32,
        path: String,
        flags: OpenFlags,
        _: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let path = normalize(&path);
        self.record("open", &path);
        {
            let mut state = self.state.lock().unwrap();
            if flags.contains(OpenFlags::CREATE) {
                state.nodes.entry(path.clone()).or_insert(Node {
                    attrs: attrs(0o100000, 0),
                    bytes: vec![],
                });
            }
            let node = state.nodes.get_mut(&path).ok_or(StatusCode::NoSuchFile)?;
            if flags.contains(OpenFlags::TRUNCATE) {
                node.bytes.clear();
                node.attrs.size = Some(0);
            }
        }
        Ok(self.new_handle(id, path))
    }
    async fn close(&mut self, id: u32, handle: String) -> Result<Status, StatusCode> {
        self.handles.remove(&handle);
        self.directories.remove(&handle);
        Ok(success(id))
    }
    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        let path = self
            .handles
            .get(&handle)
            .ok_or(StatusCode::NoSuchFile)?
            .clone();
        self.record("read", &path);
        if path == "/slow" {
            self.stop.cancelled().await;
            return Err(StatusCode::ConnectionLost);
        }
        let state = self.state.lock().unwrap();
        let node = state.nodes.get(&path).ok_or(StatusCode::NoSuchFile)?;
        let offset = usize::try_from(offset).map_err(|_| StatusCode::Failure)?;
        if offset >= node.bytes.len() {
            return Err(StatusCode::Eof);
        }
        let end = offset.saturating_add(len as usize).min(node.bytes.len());
        Ok(Data {
            id,
            data: node.bytes[offset..end].to_vec(),
        })
    }
    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        bytes: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        let path = self
            .handles
            .get(&handle)
            .ok_or(StatusCode::NoSuchFile)?
            .clone();
        self.record("write", &path);
        let offset = usize::try_from(offset).map_err(|_| StatusCode::Failure)?;
        let end = offset
            .checked_add(bytes.len())
            .filter(|n| *n <= 8 * 1024 * 1024)
            .ok_or(StatusCode::Failure)?;
        let mut state = self.state.lock().unwrap();
        let node = state.nodes.get_mut(&path).ok_or(StatusCode::NoSuchFile)?;
        node.bytes.resize(node.bytes.len().max(end), 0);
        node.bytes[offset..end].copy_from_slice(&bytes);
        node.attrs.size = Some(node.bytes.len() as u64);
        if path == "/uncertain" {
            Err(StatusCode::Failure)
        } else {
            Ok(success(id))
        }
    }
    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _: FileAttributes,
    ) -> Result<Status, StatusCode> {
        self.state.lock().unwrap().nodes.insert(
            normalize(&path),
            Node {
                attrs: attrs(0o040000, 0),
                bytes: vec![],
            },
        );
        Ok(success(id))
    }
    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        let path = normalize(&path);
        let mut state = self.state.lock().unwrap();
        if state
            .nodes
            .keys()
            .any(|p| p.starts_with(&format!("{path}/")))
        {
            return Err(StatusCode::Failure);
        }
        state.nodes.remove(&path).ok_or(StatusCode::NoSuchFile)?;
        Ok(success(id))
    }
    async fn remove(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        self.state
            .lock()
            .unwrap()
            .nodes
            .remove(&normalize(&path))
            .ok_or(StatusCode::NoSuchFile)?;
        Ok(success(id))
    }
    async fn rename(&mut self, id: u32, old: String, new: String) -> Result<Status, StatusCode> {
        let mut state = self.state.lock().unwrap();
        let old = normalize(&old);
        let new = normalize(&new);
        if state.nodes.contains_key(&new) {
            return Err(StatusCode::Failure);
        }
        let node = state.nodes.remove(&old).ok_or(StatusCode::NoSuchFile)?;
        state.nodes.insert(new, node);
        Ok(success(id))
    }
    async fn extended(
        &mut self,
        id: u32,
        request: String,
        data: Vec<u8>,
    ) -> Result<Packet, StatusCode> {
        if request != "copy-file" {
            return Err(StatusCode::OpUnsupported);
        }
        let mut data = data.as_slice();
        fn string(input: &mut &[u8]) -> Result<String, StatusCode> {
            let size = u32::from_be_bytes(
                input
                    .get(..4)
                    .ok_or(StatusCode::BadMessage)?
                    .try_into()
                    .unwrap(),
            ) as usize;
            let value = std::str::from_utf8(input.get(4..4 + size).ok_or(StatusCode::BadMessage)?)
                .map_err(|_| StatusCode::BadMessage)?
                .to_owned();
            *input = &input[4 + size..];
            Ok(value)
        }
        let from = string(&mut data)?;
        let to = string(&mut data)?;
        if data != [1] {
            return Err(StatusCode::BadMessage);
        }
        let mut state = self.state.lock().unwrap();
        let node = state
            .nodes
            .get(&from)
            .ok_or(StatusCode::NoSuchFile)?
            .clone();
        state.nodes.insert(to, node);
        Ok(Packet::Status(success(id)))
    }
}

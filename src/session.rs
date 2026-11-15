use crate::config::{private_directory, random_id};
use anyhow::{Result, ensure};
use serde_json::Value;
use std::{
    any::Any,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub const MAX_SESSIONS: usize = 16;
pub const RESOURCE_LIMIT: usize = 64;
pub const EVENT_LIMIT: usize = 32;
pub const REQUEST_LIMIT: usize = 32;
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(12 * 60 * 60);
pub const LEASE: Duration = Duration::from_secs(60);
pub struct Event {
    pub id: i64,
    pub handle: String,
    pub kind: String,
    pub body: Vec<u8>,
    pub reply: bool,
}
struct Inner {
    resources: HashMap<String, Arc<dyn Any + Send + Sync>>,
    replies: HashMap<i64, oneshot::Sender<Result<Vec<u8>>>>,
    last_access: Instant,
    last_heartbeat: Instant,
    attached: bool,
    next_event: i64,
}
pub struct Session {
    pub token: String,
    pub cache: PathBuf,
    inner: Mutex<Inner>,
    pub cancel: CancellationToken,
    pub operations: Arc<tokio::sync::Semaphore>,
    events: mpsc::Sender<Event>,
    pub receiver: tokio::sync::Mutex<mpsc::Receiver<Event>>,
}
impl Session {
    pub fn new(root: &Path) -> Result<Arc<Self>> {
        let root = crate::config::canonical_path(root)?;
        let token = random_id(16);
        let cache = root.join("sessions").join(&token);
        private_directory(&cache)?;
        let (events, receiver) = mpsc::channel(EVENT_LIMIT);
        let now = Instant::now();
        Ok(Arc::new(Self {
            token,
            cache,
            inner: Mutex::new(Inner {
                resources: HashMap::new(),
                replies: HashMap::new(),
                last_access: now,
                last_heartbeat: now,
                attached: false,
                next_event: 0,
            }),
            cancel: CancellationToken::new(),
            operations: Arc::new(tokio::sync::Semaphore::new(REQUEST_LIMIT)),
            events,
            receiver: tokio::sync::Mutex::new(receiver),
        }))
    }
    pub fn expired(&self) -> bool {
        let i = self.inner.lock().unwrap();
        self.cancel.is_cancelled()
            || i.last_access.elapsed() >= IDLE_TIMEOUT
            || i.last_heartbeat.elapsed() >= LEASE
    }
    pub fn touch(&self) {
        self.inner.lock().unwrap().last_access = Instant::now();
    }
    pub fn heartbeat(&self) {
        self.inner.lock().unwrap().last_heartbeat = Instant::now();
    }
    pub fn attach(&self) -> Result<()> {
        let mut i = self.inner.lock().unwrap();
        ensure!(
            !self.cancel.is_cancelled() && !i.attached,
            "management connection already attached"
        );
        i.attached = true;
        i.last_heartbeat = Instant::now();
        Ok(())
    }
    pub fn own<T: Any + Send + Sync>(&self, value: T) -> Result<String> {
        let mut i = self.inner.lock().unwrap();
        ensure!(
            !self.cancel.is_cancelled(),
            crate::reply::ResourceUnavailable("session closed")
        );
        ensure!(
            i.resources.len() < RESOURCE_LIMIT,
            crate::reply::ResourceUnavailable("platform resource capacity reached")
        );
        let id = random_id(16);
        i.resources.insert(id.clone(), Arc::new(value));
        Ok(id)
    }
    pub fn resource<T: Any + Send + Sync>(&self, id: &str) -> Result<Arc<T>> {
        let i = self.inner.lock().unwrap();
        ensure!(
            !self.cancel.is_cancelled(),
            crate::reply::ResourceUnavailable("session closed")
        );
        i.resources
            .get(id)
            .cloned()
            .and_then(|r| r.downcast().ok())
            .ok_or_else(|| anyhow::anyhow!("unknown session resource"))
    }
    pub fn release(&self, id: &str) {
        self.inner.lock().unwrap().resources.remove(id);
    }
    pub fn close(&self) {
        self.cancel.cancel();
        let mut i = self.inner.lock().unwrap();
        i.replies.clear();
        i.resources.clear();
    }
    pub fn emit(
        &self,
        handle: &str,
        kind: &str,
        body: Vec<u8>,
        reply: bool,
    ) -> Result<Option<oneshot::Receiver<Result<Vec<u8>>>>> {
        ensure!(
            body.len() <= crate::wire::BODY_LIMIT,
            "platform event too large"
        );
        let (tx, rx) = oneshot::channel();
        let mut i = self.inner.lock().unwrap();
        ensure!(
            !self.cancel.is_cancelled(),
            crate::reply::ResourceUnavailable("session closed")
        );
        i.next_event += 1;
        let id = i.next_event;
        if i.replies.len() >= EVENT_LIMIT
            || self
                .events
                .try_send(Event {
                    id,
                    handle: handle.into(),
                    kind: kind.into(),
                    body,
                    reply,
                })
                .is_err()
        {
            drop(i);
            self.close();
            anyhow::bail!("platform event queue overflow; resources released");
        }
        if reply {
            i.replies.insert(id, tx);
            Ok(Some(rx))
        } else {
            Ok(None)
        }
    }
    pub async fn callback(&self, handle: &str, kind: &str, value: Value) -> Result<Vec<u8>> {
        let rx = self
            .emit(handle, kind, serde_json::to_vec(&value)?, true)?
            .unwrap();
        tokio::select! {
            _=self.cancel.cancelled()=>anyhow::bail!("session closed"),
            value=rx=>value?,
        }
    }
    pub fn reply(&self, id: i64, body: Vec<u8>, failed: bool) -> Result<()> {
        ensure!(body.len() <= crate::wire::BODY_LIMIT, "reply too large");
        let sender = self
            .inner
            .lock()
            .unwrap()
            .replies
            .remove(&id)
            .ok_or_else(|| anyhow::anyhow!("callback expired or already answered"))?;
        let _ = sender.send(if failed {
            Err(anyhow::anyhow!("browser callback failed"))
        } else {
            Ok(body)
        });
        Ok(())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.close();
        let _ = std::fs::remove_dir_all(&self.cache);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resource_ownership_capacity_and_release() {
        let root =
            tempfile::tempdir_in(crate::config::canonical_path(&std::env::temp_dir()).unwrap())
                .unwrap();
        let a = Session::new(root.path()).unwrap();
        let b = Session::new(root.path()).unwrap();
        let id = a.own(42u32).unwrap();
        assert_eq!(*a.resource::<u32>(&id).unwrap(), 42);
        assert!(b.resource::<u32>(&id).is_err());
        for _ in 1..RESOURCE_LIMIT {
            a.own(0u32).unwrap();
        }
        assert_eq!(
            crate::reply::Reply::from_error(a.own(0u32).unwrap_err()).status,
            409
        );
        a.release(&id);
        assert!(a.resource::<u32>(&id).is_err());
        a.close();
        assert!(a.own(0u32).is_err());
    }
    #[test]
    fn event_overflow_closes_session() {
        let root =
            tempfile::tempdir_in(crate::config::canonical_path(&std::env::temp_dir()).unwrap())
                .unwrap();
        let a = Session::new(root.path()).unwrap();
        for _ in 0..EVENT_LIMIT {
            a.emit("h", "e", vec![], false).unwrap();
        }
        assert!(a.emit("h", "e", vec![], false).is_err());
        assert!(a.cancel.is_cancelled());
    }
    #[test]
    fn lease_idle_expiry_and_callback_identity() {
        let root =
            tempfile::tempdir_in(crate::config::canonical_path(&std::env::temp_dir()).unwrap())
                .unwrap();
        let s = Session::new(root.path()).unwrap();
        s.inner.lock().unwrap().last_heartbeat = Instant::now() - LEASE;
        assert!(s.expired());
        s.heartbeat();
        assert!(!s.expired());
        s.inner.lock().unwrap().last_access = Instant::now() - IDLE_TIMEOUT;
        assert!(s.expired());
        s.touch();
        assert!(!s.expired());
        assert!(s.reply(999, vec![], false).is_err());
        let reply = s
            .emit("callback", "approval", vec![], true)
            .unwrap()
            .unwrap();
        s.reply(1, b"true".to_vec(), false).unwrap();
        assert!(s.reply(1, vec![], false).is_err());
        assert_eq!(reply.blocking_recv().unwrap().unwrap(), b"true");
    }
}

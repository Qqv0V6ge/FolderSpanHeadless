use folderspan_headless_rust::{
    reply::Reply,
    session::Session,
    storage_accounts::{self, Storage},
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, Write},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

struct Peer {
    child: Child,
    base: String,
}
impl Peer {
    fn start() -> Self {
        let mut child = Command::new("python3")
            .arg("tools/storage_peer.py")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Self {
            child,
            base: serde_json::from_str::<Value>(&line).unwrap()["base"]
                .as_str()
                .unwrap()
                .into(),
        }
    }
    async fn control(&self, query: &str) -> Value {
        reqwest::get(format!("{}/control{query}", self.base))
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn count(&self, key: &str, target: u64) {
        tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                if self.control("").await[key].as_u64().unwrap() >= target {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(mut input) = self.child.stdin.take() {
            let _ = input.write_all(b"\n");
        }
        let _ = self.child.wait();
    }
}
async fn call(store: &Arc<Storage>, session: &Arc<Session>, path: &str, value: Value) -> Reply {
    storage_accounts::handle(
        if path == "/accounts" { "GET" } else { "POST" },
        &format!("/api/web-ui/platform/storage{path}"),
        serde_json::to_vec(&value).unwrap(),
        session,
        store,
    )
    .await
    .unwrap_or_else(Reply::from_error)
}
fn value(reply: Reply) -> Value {
    assert_eq!(reply.status, 200, "{reply:?}");
    serde_json::from_slice(&reply.body).unwrap()
}
async fn begin(store: &Arc<Storage>, session: &Arc<Session>, peer: &Peer) -> String {
    value(
        call(
            store,
            session,
            "/start",
            json!({"protocol":"Nextcloud","server":format!("{}/nc",peer.base)}),
        )
        .await,
    )["handle"]
        .as_str()
        .unwrap()
        .into()
}
#[tokio::test]
async fn cancelling_after_receiving_an_app_password_revokes_without_installing() {
    let peer = Peer::start();
    let root = tempfile::tempdir().unwrap();
    let store = Storage::load(root.path()).unwrap();
    let session = Session::new(root.path()).unwrap();
    let handle = begin(&store, &session, &peer).await;
    assert_eq!(
        value(call(&store, &session, "/poll", json!({"handle":handle})).await)["status"],
        "pending"
    );
    peer.control("?mode=block-user").await;
    let task = {
        let store = store.clone();
        let session = session.clone();
        let handle = handle.clone();
        tokio::spawn(async move { call(&store, &session, "/poll", json!({"handle":handle})).await })
    };
    peer.count("users", 1).await;
    session.release_wait(&handle).await;
    let result = tokio::time::timeout(Duration::from_secs(2), task)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(result.status, 409);
    peer.count("revokes", 1).await;
    assert!(store.accounts().is_empty());
    peer.control("?release=1").await;
    assert!(
        peer.control("").await["failures"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
#[tokio::test]
async fn caller_cancellation_still_finishes_bounded_password_revocation() {
    let peer = Peer::start();
    let root = tempfile::tempdir().unwrap();
    let store = Storage::load(root.path()).unwrap();
    let session = Session::new(root.path()).unwrap();
    let handle = begin(&store, &session, &peer).await;
    value(call(&store, &session, "/poll", json!({"handle":handle})).await);
    peer.control("?mode=block-user").await;
    let task = {
        let store = store.clone();
        let session = session.clone();
        let handle = handle.clone();
        tokio::spawn(async move { call(&store, &session, "/poll", json!({"handle":handle})).await })
    };
    peer.count("users", 1).await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    store.finish_cleanup().await;
    assert_eq!(peer.control("").await["completedRevokes"], 1);
    assert!(store.accounts().is_empty());
    session.release(&handle);
    peer.control("?release=1").await;
}

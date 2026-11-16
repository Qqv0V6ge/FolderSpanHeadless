use folderspan_headless_rust::{networks, reply::Reply, session::Session};
use serde_json::{Value, json};
use std::{
    io::BufRead,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};

struct Peer {
    child: Child,
    port: u16,
}
impl Peer {
    fn start() -> Self {
        let mut child = Command::new("python3")
            .arg("tools/s3_peer.py")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut ready = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut ready)
            .unwrap();
        let port = serde_json::from_str::<Value>(&ready).unwrap()["port"]
            .as_u64()
            .unwrap() as u16;
        Self { child, port }
    }
    async fn state(&self) -> Value {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(format!("http://127.0.0.1:{}/__state", self.port))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn session() -> (tempfile::TempDir, Arc<Session>) {
    let root = tempfile::tempdir().unwrap();
    let s = Session::new(root.path()).unwrap();
    (root, s)
}
async fn raw(s: &Arc<Session>, method: &str, path: &str, body: Vec<u8>) -> Reply {
    match tokio::time::timeout(
        Duration::from_secs(15),
        networks::handle(
            None,
            method,
            &format!("/api/web-ui/platform/networks{path}"),
            body,
            s,
        ),
    )
    .await
    .unwrap()
    {
        Ok(reply) => reply,
        Err(error) => Reply::from_error(error),
    }
}
async fn call(s: &Arc<Session>, method: &str, path: &str, value: Value) -> Reply {
    raw(s, method, path, serde_json::to_vec(&value).unwrap()).await
}
fn value(reply: Reply) -> Value {
    assert_eq!(reply.status, 200, "{reply:?}");
    serde_json::from_slice(&reply.body).unwrap()
}
fn id(reply: Reply) -> String {
    value(reply)["id"].as_str().unwrap().into()
}
async fn connection(s: &Arc<Session>, peer: &Peer) -> String {
    id(call(s,"POST","",json!({"callbackId":"s3","config":{"protocol":"S3","host":format!("http://127.0.0.1:{}/base%20path",peer.port),
        "username":"fixture-access","password":"fixture-secret","extras":{"s3":{"bucket":"fixture-bucket","region":"test-region",
        "forcePathStyle":true,"sessionToken":"temporary +/& token"}}}})).await)
}
async fn list(s: &Arc<Session>, h: &str, path: &str) -> Vec<Value> {
    let cursor = id(call(s, "POST", "/directories", json!({"handle":h,"path":path})).await);
    let mut out = vec![];
    loop {
        let page = value(
            call(
                s,
                "GET",
                &format!("/directories?handle={cursor}"),
                Value::Null,
            )
            .await,
        );
        assert!(page["entries"].as_array().unwrap().len() <= 128);
        out.extend(page["entries"].as_array().unwrap().iter().cloned());
        if page["finished"] == true {
            break;
        }
    }
    out
}
async fn mutation(s: &Arc<Session>, h: &str, op: &str, from: &str, to: &str, dir: bool) -> Reply {
    call(
        s,
        "POST",
        op,
        json!({"handle":h,"path":from,"newPath":to,"isDirectory":dir}),
    )
    .await
}
async fn upload(s: &Arc<Session>, h: &str, path: &str, size: usize) -> u16 {
    let transfer = id(call(
        s,
        "POST",
        "/upload",
        json!({"handle":h,"path":path,"size":size}),
    )
    .await);
    let mut status = 200;
    for bytes in vec![91u8; size].chunks(1024 * 1024) {
        let r = raw(
            s,
            "PUT",
            &format!("/uploads?handle={transfer}"),
            bytes.to_vec(),
        )
        .await;
        if r.status != 200 {
            status = r.status;
            break;
        }
    }
    if status == 200 {
        status = call(
            s,
            "POST",
            &format!("/uploads?handle={transfer}"),
            Value::Null,
        )
        .await
        .status;
    }
    s.release_wait(&transfer).await;
    status
}
#[tokio::test]
async fn s3_signatures_xml_pages_markers_and_copy_before_delete() {
    let peer = Peer::start();
    let (_root, s) = session();
    let h = connection(&s, &peer).await;
    let entries = list(&s, &h, "/").await;
    let file = entries.iter().find(|e| e["name"] == "中文 &.txt").unwrap();
    assert_eq!(file["size"], 2097156);
    assert_eq!(file["createdDate"], 1577836800000i64);
    assert_eq!(file["updatedDate"], 1577836800000i64);
    assert_eq!(file["isSymbolicLinkKnown"], true);
    assert_eq!(
        entries.iter().find(|e| e["name"] == "empty").unwrap()["size"],
        -1
    );
    assert_eq!(list(&s, &h, "/paged").await.len(), 300);
    for path in ["/repeat", "/malformed", "/../outside"] {
        let response = call(&s, "POST", "/directories", json!({"handle":h,"path":path})).await;
        assert_eq!(
            response.status,
            match path {
                "/repeat" => 409,
                "/malformed" => 400,
                _ => 400,
            }
        );
    }
    for (op, from, to, dir) in [
        ("/mkdir", "/new/deep", "", true),
        ("/create", "/new/deep/中文 % &.txt", "", false),
        ("/copy", "/new/deep/中文 % &.txt", "/copied #.txt", false),
        ("/rename", "/copied #.txt", "/renamed", false),
        ("/move", "/renamed", "/moved", false),
        ("/delete", "/moved", "", false),
        ("/delete-empty-directory", "/empty", "", true),
        ("/rename", "/tree", "/renamed-tree", true),
    ] {
        assert_eq!(value(mutation(&s, &h, op, from, to, dir).await), true);
    }
    assert_eq!(
        mutation(&s, &h, "/move", "/source", "/conflict", false)
            .await
            .status,
        409
    );
    assert_eq!(
        mutation(&s, &h, "/move", "/child", "/child/nested", true)
            .await
            .status,
        400
    );
    assert_eq!(
        mutation(&s, &h, "/delete-empty-directory", "/child", "", true)
            .await
            .status,
        409
    );
    assert_eq!(
        mutation(&s, &h, "/copy", "/source", "/copy-error", false)
            .await
            .status,
        500
    );
    assert_eq!(
        mutation(&s, &h, "/rename", "/renamed-tree", "/broken-tree", true)
            .await
            .status,
        500
    );
    assert_eq!(
        mutation(&s, &h, "/delete", "/outside", "", true)
            .await
            .status,
        500
    );
    let state = peer.state().await;
    assert!(state["objects"].get("renamed-tree/a").is_some());
    assert!(state["objects"].get("renamed-tree/b").is_some());
    assert!(state["objects"].get("broken-tree/a").is_some());
    assert!(state["objects"].get("source").is_some());
    let hits = state["hits"].as_array().unwrap();
    let last_copy = hits
        .iter()
        .rposition(|h| {
            h["copy"]
                .as_str()
                .unwrap()
                .starts_with("fixture-bucket/tree")
        })
        .unwrap();
    let first_delete = hits
        .iter()
        .position(|h| h["method"] == "DELETE" && h["key"].as_str().unwrap().starts_with("tree/"))
        .unwrap();
    assert!(last_copy < first_delete);
    assert_eq!(state["failures"], json!([]));
    s.close_wait().await;
}
#[tokio::test]
async fn s3_streaming_transfers_keep_lifetime_and_uncertain_writes_are_not_replayed() {
    let peer = Peer::start();
    let (_root, s) = session();
    let h = connection(&s, &peer).await;
    let size = 2 * 1024 * 1024 + 17;
    assert_eq!(upload(&s, &h, "/nested/data", size).await, 200);
    assert_eq!(upload(&s, &h, "/zero", 0).await, 200);
    assert_eq!(upload(&s, &h, "/uncertain", 3).await, 500);
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":h,"path":"/中文 &.txt","size":9}),
    )
    .await);
    s.release_wait(&h).await;
    let mut bytes = vec![];
    loop {
        let r = call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null,
        )
        .await;
        assert_eq!(r.status, 200);
        assert!(r.body.len() <= 65536);
        if r.headers["x-folderspan-end"] == "true" {
            break;
        }
        assert_eq!(r.headers["x-folderspan-size"], "2097156");
        bytes.extend(r.body);
    }
    assert_eq!(&bytes[..256], &(0..=255).collect::<Vec<u8>>());
    assert_eq!(&bytes[bytes.len() - 4..], b"tail");
    s.release_wait(&transfer).await;
    let h = connection(&s, &peer).await;
    let transfer = id(call(
        &s,
        "POST",
        "/upload",
        json!({"handle":h,"path":"/unknown","size":-1}),
    )
    .await);
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/uploads?handle={transfer}"),
            Value::Null
        )
        .await
        .status,
        500
    );
    s.release_wait(&transfer).await;
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":h,"path":"/redirect"}),
    )
    .await);
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null
        )
        .await
        .status,
        500
    );
    s.release_wait(&transfer).await;
    let state = peer.state().await;
    assert_eq!(state["objects"]["nested/data"]["size"], size);
    assert_eq!(state["objects"]["nested/"]["size"], 0);
    assert_eq!(
        state["hits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["key"] == "uncertain" && h["method"] == "PUT")
            .count(),
        1
    );
    assert!(state["objects"].get("unknown").is_none());
    assert_eq!(state["failures"], json!([]));
    s.close_wait().await;
}
#[tokio::test]
async fn s3_multipart_uses_bounded_parts_waits_for_eof_and_aborts_failure_or_cancel() {
    let peer = Peer::start();
    let (_root, s) = session();
    let h = connection(&s, &peer).await;
    let size = 16 * 1024 * 1024 + 17;
    for (path, expected) in [
        ("/multipart", 200),
        ("/failed-multipart", 500),
        ("/complete-error", 500),
        ("/complete-uncertain", 500),
    ] {
        assert_eq!(upload(&s, &h, path, size).await, expected, "{path}");
    }
    let transfer = id(call(
        &s,
        "POST",
        "/upload",
        json!({"handle":h,"path":"/cancelled","size":16*1024*1024}),
    )
    .await);
    for _ in 0..16 {
        assert_eq!(
            raw(
                &s,
                "PUT",
                &format!("/uploads?handle={transfer}"),
                vec![3; 1024 * 1024]
            )
            .await
            .status,
            200
        );
    }
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if peer.state().await["uploads"]
                .as_object()
                .unwrap()
                .values()
                .any(|u| u["key"] == "cancelled" && u["parts"].as_array().unwrap().len() == 2)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    s.release_wait(&transfer).await;
    let state = peer.state().await;
    assert_eq!(state["objects"]["multipart"]["size"], size);
    assert_eq!(state["objects"]["complete-uncertain"]["size"], size);
    assert!(state["objects"].get("cancelled").is_none());
    assert!(
        state["uploads"].as_object().unwrap().is_empty(),
        "{}",
        state["uploads"]
    );
    let hits = state["hits"].as_array().unwrap();
    assert_eq!(
        hits.iter()
            .filter(|h| h["method"] == "POST"
                && h["key"] == "complete-uncertain"
                && h["query"].get("uploadId").is_some())
            .count(),
        1
    );
    assert!(!hits.iter().any(|h| h["method"] == "POST"
        && h["key"] == "cancelled"
        && h["query"].get("uploadId").is_some()));
    assert_eq!(state["failures"], json!([]));
    s.close_wait().await;
}

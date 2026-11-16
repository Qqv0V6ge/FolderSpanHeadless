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
    encrypted: bool,
    root: std::path::PathBuf,
}
impl Peer {
    fn start() -> Self {
        let mut child = Command::new("python3")
            .arg("tools/smb_peer.py")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let info: Value = serde_json::from_str(&line).unwrap();
        eprintln!("Samba fixture: {} / {}", info["version"], info["image"]);
        Self {
            child,
            port: info["port"].as_u64().unwrap() as u16,
            encrypted: info["encrypted"].as_bool().unwrap(),
            root: info["root"].as_str().unwrap().into(),
        }
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(mut input) = self.child.stdin.take() {
            use std::io::Write;
            let _ = input.write_all(b"\n");
        }
        let _ = self.child.wait();
    }
}
async fn call(s: &Arc<Session>, method: &str, path: &str, value: Value) -> Reply {
    raw(s, method, path, serde_json::to_vec(&value).unwrap()).await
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
        Ok(r) => r,
        Err(e) => Reply::from_error(e),
    }
}
fn value(r: Reply) -> Value {
    assert_eq!(r.status, 200, "{r:?}");
    serde_json::from_slice(&r.body).unwrap()
}
fn id(r: Reply) -> String {
    value(r)["id"].as_str().unwrap().into()
}
async fn connect(s: &Arc<Session>, p: &Peer, password: &str) -> String {
    id(call(s,"POST","",json!({"callbackId":"smb","config":{"protocol":"SMB","host":format!("127.0.0.1:{}",p.port),
        "username":"root","password":password,"extras":{"smb":{"share":"fixture","domain":"FSRUST"}}}})).await)
}
async fn list(s: &Arc<Session>, h: &str, path: &str) -> Vec<Value> {
    let cursor = id(call(s, "POST", "/directories", json!({"handle":h,"path":path})).await);
    let mut entries = vec![];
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
        entries.extend(page["entries"].as_array().unwrap().clone());
        if page["finished"] == true {
            break;
        }
    }
    entries
}
#[tokio::test]
#[ignore = "requires rootless Podman and FOLDERSPAN_SMB_TEST_IMAGE (Samba); run explicitly on Linux"]
async fn samba_signed_metadata_streaming_mutations_and_symlink_boundary() {
    let p = Peer::start();
    let root = tempfile::tempdir().unwrap();
    let s = Session::new(root.path()).unwrap();
    let h = connect(&s, &p, "fixture-smb-secret").await;
    if p.encrypted {
        assert_eq!(
            call(&s, "POST", "/directories", json!({"handle":h,"path":"/"}))
                .await
                .status,
            500
        );
        s.close_wait().await;
        eprintln!("Required-encryption share rejection verified");
        return;
    }
    let entries = list(&s, &h, "/").await;
    let file = entries.iter().find(|e| e["name"] == "中文 &.txt").unwrap();
    assert_eq!(file["size"], 2097156);
    assert_eq!(file["createdDate"], 1577836800000i64);
    assert_eq!(list(&s, &h, "/paged").await.len(), 300);
    for (op, path, to, dir) in [
        ("/mkdir", "/new", "", true),
        ("/create", "/new/created", "", false),
        ("/copy", "/中文 &.txt", "/copied", false),
        ("/rename", "/copied", "/renamed", false),
        ("/move", "/renamed", "/moved", false),
        ("/delete", "/moved", "", false),
        ("/rename", "/tree", "/renamed-tree", true),
        ("/delete", "/renamed-tree", "", true),
        ("/delete-empty-directory", "/empty", "", true),
    ] {
        assert_eq!(
            value(
                call(
                    &s,
                    "POST",
                    op,
                    json!({"handle":h,"path":path,"newPath":to,"isDirectory":dir})
                )
                .await
            ),
            true,
            "{op}"
        );
    }
    assert_eq!(
        call(
            &s,
            "POST",
            "/move",
            json!({"handle":h,"path":"/new/created","newPath":"/conflict"})
        )
        .await
        .status,
        409
    );
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":h,"path":"/中文 &.txt","size":7}),
    )
    .await);
    s.release_wait(&h).await;
    let mut data = vec![];
    loop {
        let r = call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null,
        )
        .await;
        assert_eq!(r.status, 200);
        if r.headers["x-folderspan-end"] == "true" {
            break;
        }
        assert_eq!(r.headers["x-folderspan-size"], "7");
        assert!(r.body.len() <= 65536);
        data.extend(r.body);
    }
    assert_eq!(data, std::fs::read(p.root.join("中文 &.txt")).unwrap());
    s.release_wait(&transfer).await;
    let h = connect(&s, &p, "fixture-smb-secret").await;
    for size in [2 * 1024 * 1024 + 17, -1] {
        let transfer = id(call(
            &s,
            "POST",
            "/upload",
            json!({"handle":h,"path":"/uploaded","size":size}),
        )
        .await);
        for _ in 0..32 {
            assert_eq!(
                raw(
                    &s,
                    "PUT",
                    &format!("/uploads?handle={transfer}"),
                    vec![91; 65536]
                )
                .await
                .status,
                200
            );
        }
        assert_eq!(
            raw(
                &s,
                "PUT",
                &format!("/uploads?handle={transfer}"),
                vec![91; 17]
            )
            .await
            .status,
            200
        );
        assert_eq!(
            value(
                call(
                    &s,
                    "POST",
                    &format!("/uploads?handle={transfer}"),
                    Value::Null
                )
                .await
            ),
            true
        );
        assert_eq!(
            std::fs::read(p.root.join("uploaded")).unwrap(),
            vec![91; 2 * 1024 * 1024 + 17]
        );
        s.release_wait(&transfer).await;
    }
    let bad = connect(&s, &p, "wrong-password").await;
    assert_eq!(
        call(&s, "POST", "/directories", json!({"handle":bad,"path":"/"}))
            .await
            .status,
        500
    );
    assert_ne!(
        call(
            &s,
            "POST",
            "/directories",
            json!({"handle":h,"path":"/link"})
        )
        .await
        .status,
        200
    );
    assert_eq!(
        std::fs::read(p.root.parent().unwrap().join("outside/sentinel")).unwrap(),
        b"outside"
    );
    s.close_wait().await;
}

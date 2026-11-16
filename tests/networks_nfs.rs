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
    mount_port: u16,
}
impl Peer {
    fn start() -> Self {
        let mut child = Command::new("python3")
            .arg("tools/nfs_peer.py")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let info: Value = serde_json::from_str(&line).unwrap();
        eprintln!("Ganesha fixture: {} / {}", info["version"], info["image"]);
        Self {
            child,
            port: info["port"].as_u64().unwrap() as u16,
            mount_port: info["mountPort"].as_u64().unwrap() as u16,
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
async fn call(s: &Arc<Session>, method: &str, path: &str, value: Value) -> Reply {
    raw(s, method, path, serde_json::to_vec(&value).unwrap()).await
}
fn value(r: Reply) -> Value {
    assert_eq!(r.status, 200, "{r:?}");
    serde_json::from_slice(&r.body).unwrap()
}
fn id(r: Reply) -> String {
    value(r)["id"].as_str().unwrap().into()
}
async fn connect(s: &Arc<Session>, p: &Peer, version: u32) -> String {
    id(call(s,"POST","",json!({"callbackId":"nfs","config":{"protocol":"NFS","host":format!("nfs://127.0.0.1:{}",p.port),
        "username":"","password":"","extras":{"nfs":{"version":version,"exportPath":"/fixture","mountPort":p.mount_port}}}})).await)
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
        assert!(page["entries"].as_array().unwrap().len() <= 128);
        entries.extend(page["entries"].as_array().unwrap().iter().cloned());
        if page["finished"] == true {
            break;
        }
    }
    entries
}
async fn download(s: &Arc<Session>, h: &str, path: &str, size: i64) -> Vec<u8> {
    let transfer = id(call(
        s,
        "POST",
        "/download",
        json!({"handle":h,"path":path,"size":size}),
    )
    .await);
    let mut data = vec![];
    loop {
        let r = call(
            s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null,
        )
        .await;
        assert_eq!(r.status, 200, "{r:?}");
        assert!(r.body.len() <= 65536);
        if r.headers["x-folderspan-end"] == "true" {
            break;
        }
        if size >= 0 {
            assert_eq!(r.headers["x-folderspan-size"], size.to_string());
        }
        data.extend(r.body);
    }
    s.release_wait(&transfer).await;
    data
}
#[tokio::test]
#[ignore = "requires rootless Podman and Ganesha MEM fixture; run explicitly on Linux"]
async fn ganesha_v3_and_v40_metadata_pages_mutations_and_streams() {
    let peer = Peer::start();
    let root = tempfile::tempdir().unwrap();
    let s = Session::new(root.path()).unwrap();
    let data = (0..=255u8)
        .cycle()
        .take(1024 * 1024)
        .chain(b"tail".iter().copied())
        .collect::<Vec<_>>();
    for version in [3, 4] {
        eprintln!("NFS version {version}");
        let h = connect(&s, &peer, version).await;
        let caps = value(call(&s, "POST", "/capabilities", json!({"handle":h,"path":"/"})).await);
        assert_eq!(caps["sync"], false);
        assert_eq!(caps["write"], true);
        let entries = list(&s, &h, "/").await;
        let file = entries.iter().find(|e| e["name"] == "中文 &.txt").unwrap();
        assert_eq!(file["size"], data.len());
        assert_eq!(file["updatedDate"], 1577836800000i64);
        assert_eq!(file["createdDate"], 0);
        assert!(
            entries
                .iter()
                .any(|e| e["name"] == "link" && e["isSymbolicLink"] == true)
        );
        assert_eq!(list(&s, &h, "/paged").await.len(), 300);
        assert_eq!(
            call(
                &s,
                "POST",
                "/directories",
                json!({"handle":h,"path":"/link"})
            )
            .await
            .status,
            409
        );
        for op in ["/copy", "/delete-empty-directory"] {
            assert_eq!(
                call(
                    &s,
                    "POST",
                    op,
                    json!({"handle":h,"path":"/empty","newPath":"/copy"})
                )
                .await
                .status,
                500
            );
        }
        let base = format!("/v{version}");
        for (op, path, to, dir) in [
            ("/mkdir", base.clone(), String::new(), true),
            (
                "/create",
                format!("{base}/中文 file "),
                String::new(),
                false,
            ),
            (
                "/rename",
                format!("{base}/中文 file "),
                format!("{base}/renamed "),
                false,
            ),
            (
                "/move",
                format!("{base}/renamed "),
                format!("{base}/moved"),
                false,
            ),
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
                json!({"handle":h,"path":format!("{base}/moved"),"newPath":"/中文 &.txt"})
            )
            .await
            .status,
            409
        );
        assert_eq!(
            download(&s, &h, "/中文 &.txt", data.len() as i64).await,
            data
        );
        let size = 1024 * 1024 + 17;
        let path = format!("{base}/uploaded");
        let transfer = id(call(
            &s,
            "POST",
            "/upload",
            json!({"handle":h,"path":path,"size":size}),
        )
        .await);
        s.release_wait(&h).await;
        for bytes in vec![91u8; size].chunks(65536) {
            assert_eq!(
                raw(
                    &s,
                    "PUT",
                    &format!("/uploads?handle={transfer}"),
                    bytes.to_vec()
                )
                .await
                .status,
                200
            );
        }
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
        s.release_wait(&transfer).await;
        let h = connect(&s, &peer, version).await;
        assert_eq!(download(&s, &h, &path, size as i64).await, vec![91u8; size]);
        let wrong = id(call(
            &s,
            "POST",
            "/download",
            json!({"handle":h,"path":"/中文 &.txt","size":9}),
        )
        .await);
        assert_eq!(
            call(
                &s,
                "GET",
                &format!("/downloads?handle={wrong}"),
                Value::Null
            )
            .await
            .status,
            409
        );
        s.release_wait(&wrong).await;
        let unknown = id(call(
            &s,
            "POST",
            "/upload",
            json!({"handle":h,"path":format!("{base}/unknown"),"size":-1}),
        )
        .await);
        assert_eq!(
            call(
                &s,
                "POST",
                &format!("/uploads?handle={unknown}"),
                Value::Null
            )
            .await
            .status,
            400
        );
        s.release_wait(&unknown).await;
        let cancelled = id(call(
            &s,
            "POST",
            "/download",
            json!({"handle":h,"path":"/中文 &.txt","size":data.len()}),
        )
        .await);
        tokio::time::sleep(Duration::from_millis(50)).await;
        tokio::time::timeout(Duration::from_secs(3), s.release_wait(&cancelled))
            .await
            .unwrap();
        s.release_wait(&h).await;
    }
    s.close_wait().await;
}

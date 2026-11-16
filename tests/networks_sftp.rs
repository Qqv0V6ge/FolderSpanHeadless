#[path = "support/sftp_peer.rs"]
mod peer;
use base64::{Engine, engine::general_purpose::STANDARD};
use folderspan_headless_rust::{networks, reply::Reply, session::Session};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha1::Sha1;
use std::{sync::Arc, time::Duration};
fn session() -> (tempfile::TempDir, Arc<Session>) {
    let root = tempfile::tempdir().unwrap();
    let s = Session::new(root.path()).unwrap();
    (root, s)
}
async fn raw(s: &Arc<Session>, method: &str, path: &str, body: Vec<u8>) -> anyhow::Result<Reply> {
    tokio::time::timeout(
        Duration::from_secs(15),
        networks::handle(
            None,
            method,
            &format!("/api/web-ui/platform/networks{path}"),
            body,
            s,
        ),
    )
    .await?
}
async fn call(s: &Arc<Session>, method: &str, path: &str, value: Value) -> anyhow::Result<Reply> {
    raw(s, method, path, serde_json::to_vec(&value)?).await
}
fn value(reply: Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap()
}
fn id(reply: Reply) -> String {
    value(reply)["id"].as_str().unwrap().into()
}
async fn connection(s: &Arc<Session>, p: &peer::Peer, known: &str, key: bool) -> String {
    let private = if key {
        p.user_key
            .to_openssh(russh::keys::ssh_key::LineEnding::LF)
            .unwrap()
            .to_string()
    } else {
        String::new()
    };
    id(call(s,"POST","",json!({"callbackId":"host-key","config":{"protocol":"SFTP","host":format!("127.0.0.1:{}",p.port),"username":"alice","password":if key{""}else{"secret"},"extras":{"sftp":{"knownHosts":known,"privateKey":private}}}})).await.unwrap())
}
async fn list(s: &Arc<Session>, h: &str, path: &str) -> Value {
    let cursor = id(
        call(s, "POST", "/directories", json!({"handle":h,"path":path}))
            .await
            .unwrap(),
    );
    value(
        call(
            s,
            "GET",
            &format!("/directories?handle={cursor}"),
            Value::Null,
        )
        .await
        .unwrap(),
    )
}
#[tokio::test]
async fn sftp_metadata_pages_mutations_and_remote_components_are_checked() {
    let p = peer::Peer::start().await;
    let (_root, s) = session();
    let h = connection(&s, &p, &p.known_hosts(), false).await;
    let entries = list(&s, &h, "/").await["entries"]
        .as_array()
        .unwrap()
        .clone();
    assert!(entries.iter().any(|e| e["name"] == "中文 &.txt"
        && e["size"] == 7
        && e["updatedDate"] == 1_700_000_000_000i64));
    assert!(
        entries
            .iter()
            .any(|e| e["name"] == "link" && e["isSymbolicLink"] == true)
    );
    assert!(
        entries
            .iter()
            .any(|e| e["name"] == ".hidden" && e["isHidden"] == true)
    );
    assert!(!entries.iter().any(|e| e["name"] == ".."));
    let cursor = id(call(
        &s,
        "POST",
        "/directories",
        json!({"handle":h,"path":"/paged"}),
    )
    .await
    .unwrap());
    for (count, end) in [(128, false), (128, false), (44, true)] {
        let page = value(
            call(
                &s,
                "GET",
                &format!("/directories?handle={cursor}"),
                Value::Null,
            )
            .await
            .unwrap(),
        );
        assert_eq!(page["entries"].as_array().unwrap().len(), count);
        assert_eq!(page["finished"], end);
    }
    for (op, path, to, dir) in [
        ("/mkdir", "/empty", "", true),
        ("/create", "/new file ", "", false),
        ("/copy", "/new file ", "/copied", false),
        ("/rename", "/copied", "/renamed", false),
        ("/move", "/renamed", "/moved", false),
        ("/delete", "/moved", "", false),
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
                .unwrap()
            ),
            true
        );
    }
    assert!(p.state.lock().unwrap().nodes.contains_key("/new file "));
    assert_eq!(
        Reply::from_error(
            call(
                &s,
                "POST",
                "/move",
                json!({"handle":h,"path":"/data.bin","newPath":"/existing"})
            )
            .await
            .unwrap_err()
        )
        .status,
        409
    );
    for path in ["/link", "/link/child", "/special"] {
        let error = call(&s, "POST", "/directories", json!({"handle":h,"path":path}))
            .await
            .unwrap_err();
        assert_eq!(Reply::from_error(error).status, 403);
    }
    assert!(
        !p.state
            .lock()
            .unwrap()
            .operations
            .iter()
            .any(|(op, path)| op == "opendir" && path.starts_with("/link"))
    );
    assert!(
        call(
            &s,
            "POST",
            "/delete-empty-directory",
            json!({"handle":h,"path":"/"})
        )
        .await
        .is_err()
    );
    s.close_wait().await;
}
#[tokio::test]
async fn sftp_browser_key_approval_precedes_auth_and_cancel_does_not_leak_callbacks() {
    let p = peer::Peer::start().await;
    let (_root, s) = session();
    let h = connection(&s, &p, "", false).await;
    let pending = {
        let s = s.clone();
        let h = h.clone();
        tokio::spawn(async move {
            call(&s, "POST", "/directories", json!({"handle":h,"path":"/"})).await
        })
    };
    let event = tokio::time::timeout(Duration::from_secs(5), s.next_event())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(event.kind, "sftp-host-key");
    assert_eq!(event.handle, "host-key");
    assert!(event.reply);
    let key: Value = serde_json::from_slice(&event.body).unwrap();
    assert_eq!(key["host"], "127.0.0.1");
    assert_eq!(key["port"], p.port);
    assert_eq!(
        key["fingerprint"],
        p.host.fingerprint(russh::keys::HashAlg::Sha256).to_string()
    );
    assert_eq!(p.state.lock().unwrap().passwords, 0);
    s.reply(event.id, b"true".to_vec(), false).unwrap();
    assert!(pending.await.unwrap().unwrap().status == 200);
    for _ in 0..40 {
        let pending = {
            let s = s.clone();
            let h = h.clone();
            tokio::spawn(async move {
                call(&s, "POST", "/directories", json!({"handle":h,"path":"/"})).await
            })
        };
        let event = tokio::time::timeout(Duration::from_secs(5), s.next_event())
            .await
            .unwrap()
            .unwrap();
        pending.abort();
        let _ = pending.await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        assert!(s.reply(event.id, b"true".to_vec(), false).is_err());
    }
    let pending = {
        let s = s.clone();
        let h = h.clone();
        tokio::spawn(async move {
            call(&s, "POST", "/directories", json!({"handle":h,"path":"/"})).await
        })
    };
    let event = s.next_event().await.unwrap();
    s.reply(event.id, b"false".to_vec(), false).unwrap();
    assert!(pending.await.unwrap().is_err());
    assert_eq!(p.state.lock().unwrap().passwords, 1);
    s.close_wait().await;
}
#[tokio::test]
async fn sftp_private_key_streams_survive_parent_release_and_preserve_uncertain_writes() {
    let p = peer::Peer::start().await;
    let (_root, s) = session();
    let h = connection(&s, &p, &p.known_hosts(), true).await;
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":h,"path":"data.bin","size":-1}),
    )
    .await
    .unwrap());
    s.release_wait(&h).await;
    let mut data = vec![];
    loop {
        let part = call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null,
        )
        .await
        .unwrap();
        assert!(part.body.len() <= 65536);
        let end = part.headers["x-folderspan-end"] == "true";
        data.extend(part.body);
        if end {
            break;
        }
    }
    assert_eq!(data.len(), 2 * 1024 * 1024 + 4);
    s.release_wait(&transfer).await;
    let h = connection(&s, &p, &p.known_hosts(), true).await;
    let transfer = id(call(
        &s,
        "POST",
        "/upload",
        json!({"handle":h,"path":"/uploaded","size":-1}),
    )
    .await
    .unwrap());
    s.release_wait(&h).await;
    for bytes in data.chunks(65536) {
        assert_eq!(
            raw(
                &s,
                "PUT",
                &format!("/uploads?handle={transfer}"),
                bytes.to_vec()
            )
            .await
            .unwrap()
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
            .unwrap()
        ),
        true
    );
    assert_eq!(p.state.lock().unwrap().nodes["/uploaded"].bytes, data);
    s.release_wait(&transfer).await;
    let h = connection(&s, &p, &p.known_hosts(), true).await;
    let transfer = id(call(
        &s,
        "POST",
        "/upload",
        json!({"handle":h,"path":"/uncertain","size":3}),
    )
    .await
    .unwrap());
    raw(
        &s,
        "PUT",
        &format!("/uploads?handle={transfer}"),
        b"abc".to_vec(),
    )
    .await
    .unwrap();
    let terminal = call(
        &s,
        "POST",
        &format!("/uploads?handle={transfer}"),
        Value::Null,
    )
    .await;
    assert_eq!(
        terminal
            .map(|r| r.status)
            .unwrap_or_else(|e| Reply::from_error(e).status),
        500
    );
    assert_eq!(p.state.lock().unwrap().nodes["/uncertain"].bytes, b"abc");
    assert_eq!(
        p.state
            .lock()
            .unwrap()
            .operations
            .iter()
            .filter(|(op, path)| op == "write" && path == "/uncertain")
            .count(),
        1
    );
    assert_eq!(p.state.lock().unwrap().passwords, 0);
    assert!(p.state.lock().unwrap().public_keys > 0);
    s.close_wait().await;
}
#[tokio::test]
async fn sftp_hashed_known_hosts_changed_key_and_cancel_are_enforced() {
    let p = peer::Peer::start().await;
    let other = peer::Peer::start().await;
    let (_root, s) = session();
    let salt = b"fixture-salt";
    let hash = <Hmac<Sha1> as Mac>::new_from_slice(salt)
        .unwrap()
        .chain_update(format!("[127.0.0.1]:{}", p.port))
        .finalize()
        .into_bytes();
    let known = format!(
        "|1|{}|{} {}",
        STANDARD.encode(salt),
        STANDARD.encode(hash),
        p.host.to_openssh().unwrap()
    );
    let h = connection(&s, &p, &known, false).await;
    list(&s, &h, "/").await;
    let bad = format!(
        "[127.0.0.1]:{} {}",
        p.port,
        other.host.to_openssh().unwrap()
    );
    let changed = connection(&s, &p, &bad, false).await;
    assert!(
        call(
            &s,
            "POST",
            "/directories",
            json!({"handle":changed,"path":"/"})
        )
        .await
        .is_err()
    );
    assert_eq!(p.state.lock().unwrap().passwords, 1);
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":h,"path":"/slow","size":1}),
    )
    .await
    .unwrap());
    let pending = {
        let s = s.clone();
        let transfer = transfer.clone();
        tokio::spawn(async move {
            call(
                &s,
                "GET",
                &format!("/downloads?handle={transfer}"),
                Value::Null,
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!pending.is_finished());
    s.release_wait(&transfer).await;
    assert!(pending.await.unwrap().is_err());
    s.close_wait().await;
}

#[path = "support/ftp_peer.rs"]
mod ftp_peer;
use folderspan_headless_rust::{networks, reply::Reply, session::Session};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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
async fn call(s: &Arc<Session>, method: &str, path: &str, body: Value) -> anyhow::Result<Reply> {
    raw(s, method, path, serde_json::to_vec(&body)?).await
}
fn value(reply: Reply) -> Value {
    serde_json::from_slice(&reply.body).unwrap()
}
fn id(reply: Reply) -> String {
    value(reply)["id"].as_str().unwrap().into()
}
async fn connection(
    s: &Arc<Session>,
    p: &ftp_peer::Peer,
    passive: bool,
    encoding: &str,
    ftps: bool,
) -> String {
    id(call(s,"POST","",json!({"callbackId":"network","config":{"protocol":"FTP","host":format!("127.0.0.1:{}",p.port),"username":"alice","password":"secret","extras":{"ftp":{"passiveMode":passive,"pathEncoding":encoding,"ftpsEnabled":ftps}}}})).await.unwrap())
}
async fn list(s: &Arc<Session>, handle: &str, path: &str) -> Value {
    let cursor = id(call(
        s,
        "POST",
        "/directories",
        json!({"handle":handle,"path":path}),
    )
    .await
    .unwrap());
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
async fn ftp_metadata_hidden_symlink_pagination_mutation_and_move_conflict() {
    let mut p = ftp_peer::Peer::start("utf-8", None).await;
    let (_root, s) = session();
    let handle = connection(&s, &p, true, "Auto", false).await;
    let page = list(&s, &handle, "/").await;
    let entries = page["entries"].as_array().unwrap();
    assert!(page["finished"].as_bool().unwrap());
    assert!(
        entries
            .iter()
            .any(|e| e["name"] == ".hidden" && e["isHidden"] == true)
    );
    assert!(entries.iter().any(|e| e["name"] == "link"
        && e["isSymbolicLink"] == true
        && e["isSymbolicLinkKnown"] == true));
    assert!(entries.iter().all(|e| e["name"] != ".."));
    let stat = value(
        call(
            &s,
            "POST",
            "/stat",
            json!({"handle":handle,"path":"/中文 &.txt"}),
        )
        .await
        .unwrap(),
    );
    assert_eq!(stat["size"], 7);
    let cursor = id(call(
        &s,
        "POST",
        "/directories",
        json!({"handle":handle,"path":"/paged"}),
    )
    .await
    .unwrap());
    for (count, finished) in [(128, false), (128, false), (44, true)] {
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
        assert_eq!(page["finished"], finished);
    }
    for (op, path, to, dir) in [
        ("/mkdir", "/empty", "", true),
        ("/create", "/created", "", false),
        ("/copy", "/created", "/copy", false),
        ("/rename", "/copy", "/renamed", false),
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
                    json!({"handle":handle,"path":path,"newPath":to,"isDirectory":dir})
                )
                .await
                .unwrap()
            ),
            true
        );
    }
    assert_eq!(
        value(
            call(
                &s,
                "POST",
                "/delete",
                json!({"handle":handle,"path":"/absent"})
            )
            .await
            .unwrap()
        ),
        false
    );
    let error = call(
        &s,
        "POST",
        "/move",
        json!({"handle":handle,"path":"/data.bin","newPath":"/existing"}),
    )
    .await
    .unwrap_err();
    assert_eq!(Reply::from_error(error).status, 409);
    assert!(
        call(
            &s,
            "POST",
            "/delete-empty-directory",
            json!({"handle":handle,"path":"/"})
        )
        .await
        .is_err()
    );
    assert!(
        call(
            &s,
            "POST",
            "/create",
            json!({"handle":handle,"path":"/bad\r\nDELE /existing"})
        )
        .await
        .is_err()
    );
    let records = p.records();
    assert!(!serde_json::to_string(&records).unwrap().contains("secret"));
    assert!(
        records
            .iter()
            .any(|v| v["operation"] == "LIST" && v["argument"] == "-a /")
    );
    s.close_wait().await;
    p.close().await;
}
#[tokio::test]
async fn ftp_active_and_passive_streams_keep_transfer_ownership_and_unknown_lengths() {
    for passive in [true, false] {
        let mut p = ftp_peer::Peer::start("utf-8", None).await;
        let (_root, s) = session();
        let handle = connection(&s, &p, passive, "Utf8", false).await;
        let transfer = id(call(
            &s,
            "POST",
            "/download",
            json!({"handle":handle,"path":"/data.bin","size":-1}),
        )
        .await
        .unwrap());
        s.release_wait(&handle).await;
        let mut data = vec![];
        loop {
            let reply = call(
                &s,
                "GET",
                &format!("/downloads?handle={transfer}"),
                Value::Null,
            )
            .await
            .unwrap();
            assert!(reply.body.len() <= 65536);
            let end = reply.headers["x-folderspan-end"] == "true";
            if !end {
                assert_eq!(reply.headers["x-folderspan-size"], "0");
            }
            data.extend(reply.body);
            if end {
                break;
            }
        }
        let expected: Vec<u8> = (0..256)
            .map(|i| i as u8)
            .cycle()
            .take(256 * 8192)
            .chain(b"tail".iter().copied())
            .collect();
        assert_eq!(data, expected);
        s.release_wait(&transfer).await;
        let handle = connection(&s, &p, passive, "Utf8", false).await;
        let transfer = id(call(
            &s,
            "POST",
            "/upload",
            json!({"handle":handle,"path":"/uploaded","size":-1}),
        )
        .await
        .unwrap());
        s.release_wait(&handle).await;
        for chunk in expected.chunks(65536) {
            raw(
                &s,
                "PUT",
                &format!("/uploads?handle={transfer}"),
                chunk.to_vec(),
            )
            .await
            .unwrap();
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
        let records = p.records();
        let completed = records
            .iter()
            .find(|r| r["operation"] == "STOR_COMPLETE" && r["path"] == "/uploaded")
            .unwrap();
        assert_eq!(completed["size"], expected.len());
        assert_eq!(completed["sha256"], hex::encode(Sha256::digest(&expected)));
        assert!(
            records
                .iter()
                .any(|r| r["operation"] == if passive { "PASV" } else { "PORT" })
        );
        s.close_wait().await;
        p.close().await;
    }
}
#[tokio::test]
async fn ftp_cancel_length_error_and_uncertain_write_are_not_replayed() {
    let mut p = ftp_peer::Peer::start("utf-8", None).await;
    let (_root, s) = session();
    let handle = connection(&s, &p, true, "Utf8", false).await;
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":handle,"path":"/slow","size":1}),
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
    for (path, declared, bytes) in [
        ("/short", 3, b"ab".as_slice()),
        ("/long", 1, b"ab".as_slice()),
        ("/uncertain", 3, b"abc".as_slice()),
    ] {
        let transfer = id(call(
            &s,
            "POST",
            "/upload",
            json!({"handle":handle,"path":path,"size":declared}),
        )
        .await
        .unwrap());
        let sent = raw(
            &s,
            "PUT",
            &format!("/uploads?handle={transfer}"),
            bytes.to_vec(),
        )
        .await;
        if sent.is_ok() {
            let ended = call(
                &s,
                "POST",
                &format!("/uploads?handle={transfer}"),
                Value::Null,
            )
            .await;
            assert_eq!(
                ended
                    .map(|r| r.status)
                    .unwrap_or_else(|e| Reply::from_error(e).status),
                409
            );
        }
        s.release_wait(&transfer).await;
    }
    assert_eq!(
        p.records()
            .iter()
            .filter(|r| r["operation"] == "STOR" && r["argument"] == "/uncertain")
            .count(),
        1
    );
    s.close_wait().await;
    p.close().await;
}
#[tokio::test]
async fn ftp_non_utf8_paths_roundtrip_and_ftps_never_downgrades() {
    for (label, encoding, name) in [
        ("Gb18030", "gb18030", "中文.txt"),
        ("ShiftJis", "shift_jis", "日本語.txt"),
        ("Cp949", "cp949", "한국어.txt"),
        ("Windows1251", "cp1251", "файл.txt"),
    ] {
        let mut p = ftp_peer::Peer::start(encoding, None).await;
        let (_root, s) = session();
        let handle = connection(&s, &p, true, label, false).await;
        call(
            &s,
            "POST",
            "/create",
            json!({"handle":handle,"path":format!("/{name}")}),
        )
        .await
        .unwrap();
        assert!(
            list(&s, &handle, "/").await["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["name"] == name)
        );
        s.close_wait().await;
        p.close().await;
    }
    let mut p = ftp_peer::Peer::start("utf-8", None).await;
    let (_root, s) = session();
    let handle = connection(&s, &p, true, "Utf8", true).await;
    assert!(
        call(
            &s,
            "POST",
            "/directories",
            json!({"handle":handle,"path":"/"})
        )
        .await
        .is_err()
    );
    let records = p.records();
    assert_eq!(
        records.iter().filter(|r| r["operation"] == "AUTH").count(),
        1
    );
    assert!(
        !records
            .iter()
            .any(|r| r["operation"] == "USER" || r["operation"] == "PASS")
    );
    s.close_wait().await;
    p.close().await;
}

use super::*;
use std::{
    io::{BufRead, Write},
    process::{Child, Command, Stdio},
};
struct Peer {
    child: Child,
    base: String,
}
impl Peer {
    fn start() -> Self {
        let mut child = Command::new("python3")
            .arg("tools/cloud_peer.py")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let value: Value = serde_json::from_str(&line).unwrap();
        Self {
            child,
            base: value["base"].as_str().unwrap().into(),
        }
    }
    async fn control(&self, mode: Option<&str>) -> Value {
        let mut url = Url::parse(&format!("{}/control", self.base)).unwrap();
        if let Some(mode) = mode {
            url.query_pairs_mut().append_pair("mode", mode);
        }
        client()
            .unwrap()
            .get(url)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    fn cloud(&self, protocol: &str, root: &std::path::Path) -> Cloud {
        let store = Storage::cloud_fixture(root, protocol);
        let mut cloud = Cloud::new(
            protocol,
            &json!({"cloud":{"accountId":"official_fixture_account_123456",
            "rootId":if protocol=="Dropbox"{"id:R"}else{"root"},"connectionId":"fixture"}}),
            store,
        )
        .unwrap();
        cloud.peer = Some(Url::parse(&self.base).unwrap());
        cloud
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
fn selected(cloud: &Cloud, id: &str, parent: &str) -> Value {
    let id = if cloud.backend == Backend::Dropbox {
        format!("id:{id}")
    } else {
        id.into()
    };
    let parent = if cloud.backend == Backend::Dropbox {
        format!("id:{parent}")
    } else {
        parent.into()
    };
    json!({"id":id,"parentId":parent})
}
async fn download(
    cloud: &Cloud,
    path: &str,
    size: i64,
    reference: Option<&Value>,
) -> (Result<()>, Vec<u8>) {
    let (tx, mut rx) = mpsc::channel(1);
    let read = async {
        let result = cloud.download(path, size, &tx, reference).await;
        drop(tx);
        result
    };
    let consume = async {
        let mut result = Vec::new();
        while let Some(part) = rx.recv().await {
            let (bytes, _) = part.unwrap();
            assert!(bytes.len() <= 65536);
            result.extend(bytes);
        }
        result
    };
    tokio::join!(read, consume)
}
async fn upload(cloud: &Cloud, path: &str, data: &[u8], reference: Option<&Value>) -> Result<bool> {
    let (tx, rx) = mpsc::channel(1);
    let send = async {
        for part in data.chunks(65536) {
            if tx.send(part.to_vec()).await.is_err() {
                break;
            }
        }
        drop(tx);
    };
    let consumed = Arc::new(AtomicU64::new(0));
    let operation = cloud.upload(path, data.len() as i64, rx, consumed.clone(), reference);
    let (_, result) = tokio::join!(send, operation);
    if result.is_ok() {
        assert_eq!(consumed.load(Ordering::Acquire), data.len() as u64);
    }
    result
}
#[tokio::test]
async fn cloud_ids_duplicate_names_root_guards_and_selected_destination_parents() {
    for protocol in ["GoogleDrive", "Dropbox"] {
        let peer = Peer::start();
        let root = tempfile::tempdir().unwrap();
        let cloud = peer.cloud(protocol, root.path());
        let entries = cloud.list("/", None).await.unwrap();
        assert_eq!(entries.iter().filter(|e| e.name == "same.txt").count(), 2);
        assert!(cloud.stat("/same.txt", None).await.is_err());
        let b = selected(&cloud, "B", "R");
        assert_eq!(
            cloud.stat("/stale-label", Some(&b)).await.unwrap().name,
            "same.txt"
        );
        let (result, data) = download(&cloud, "/stale-label", 7, Some(&b)).await;
        result.unwrap();
        assert_eq!(data, b"payload");
        let outside = selected(&cloud, "O", "R");
        assert!(cloud.stat("/outside", Some(&outside)).await.is_err());
        let prefix = if protocol == "Dropbox" { "id:" } else { "" };
        let target = json!({"ancestorId":format!("{prefix}P"),"ancestorPath":"/target"});
        cloud
            .mutate(
                "/move",
                "/source/old.txt",
                "/target/new.txt",
                false,
                Some(&selected(&cloud, "F", "S")),
                Some(&target),
            )
            .await
            .unwrap();
        assert_eq!(
            cloud
                .stat("/target/new.txt", Some(&selected(&cloud, "F", "P")))
                .await
                .unwrap()
                .name,
            "new.txt"
        );
        assert!(
            cloud
                .mutate(
                    "/move",
                    "/target/new.txt",
                    "/target/new.txt",
                    false,
                    Some(&selected(&cloud, "F", "P")),
                    Some(&target)
                )
                .await
                .is_err()
        );
        assert!(
            peer.control(None).await["failures"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
#[tokio::test]
async fn cloud_streams_literal_unicode_names_mutations_and_exact_replacements() {
    let data = (0..300_001).map(|n| (n % 251) as u8).collect::<Vec<_>>();
    for protocol in ["GoogleDrive", "Dropbox"] {
        let peer = Peer::start();
        let root = tempfile::tempdir().unwrap();
        let cloud = peer.cloud(protocol, root.path());
        let path = "/新 😀 .bin ";
        assert!(upload(&cloud, path, &data, None).await.unwrap());
        let entry = cloud
            .list("/", None)
            .await
            .unwrap()
            .into_iter()
            .find(|e| e.name == "新 😀 .bin ")
            .unwrap();
        let (result, received) =
            download(&cloud, path, data.len() as i64, entry.reference.as_ref()).await;
        result.unwrap();
        assert_eq!(received, data);
        cloud
            .mutate(
                "/rename",
                path,
                "/尾部 .txt ",
                false,
                entry.reference.as_ref(),
                None,
            )
            .await
            .unwrap();
        assert_eq!(
            cloud
                .stat("/尾部 .txt ", entry.reference.as_ref())
                .await
                .unwrap()
                .name,
            "尾部 .txt "
        );
        assert!(
            upload(
                &cloud,
                "/unrelated-label",
                b"replacement",
                entry.reference.as_ref()
            )
            .await
            .unwrap()
        );
        let (result, received) =
            download(&cloud, "/尾部 .txt ", 11, entry.reference.as_ref()).await;
        result.unwrap();
        assert_eq!(received, b"replacement");
        cloud
            .mutate("/mkdir", "/folder", "", true, None, None)
            .await
            .unwrap();
        cloud
            .mutate("/mkdir", "/folder", "", true, None, None)
            .await
            .unwrap();
        cloud
            .mutate("/delete", "/folder", "", true, None, None)
            .await
            .unwrap();
        cloud
            .mutate("/create", "/zero", "", false, None, None)
            .await
            .unwrap();
        assert_eq!(cloud.stat("/zero", None).await.unwrap().size, 0);
        cloud
            .mutate(
                "/delete",
                "/尾部 .txt ",
                "",
                false,
                entry.reference.as_ref(),
                None,
            )
            .await
            .unwrap();
        assert!(
            peer.control(None).await["failures"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
#[tokio::test]
async fn cloud_resume_tracks_offsets_never_replays_uncertain_commits_and_cancels_locally() {
    for protocol in ["GoogleDrive", "Dropbox"] {
        let peer = Peer::start();
        let root = tempfile::tempdir().unwrap();
        let cloud = peer.cloud(protocol, root.path());
        let size = 524_289;
        let path = Path {
            path: "/resume.bin".into(),
            reference: None,
        };
        let mut session = cloud.start_upload(&path, size).await.unwrap();
        let public = session.state("opaque");
        for secret in ["private-", "secret", "upload_id", "binding"] {
            assert!(!public.to_string().contains(secret));
        }
        session = cloud.query_upload(&session).await.unwrap();
        assert_eq!(session.confirmed_offset, 0);
        assert!(cloud.upload_chunk(&session, 1, &[1]).await.is_err());
        let first = vec![3; 256 * 1024];
        session = cloud.upload_chunk(&session, 0, &first).await.unwrap();
        assert_eq!(session.confirmed_offset, first.len() as i64);
        session = cloud.query_upload(&session).await.unwrap();
        assert_eq!(session.confirmed_offset, first.len() as i64);
        if protocol == "GoogleDrive" {
            assert!(cloud.finish_upload(&session).await.unwrap().status == Status::Uploading);
        } else {
            assert!(cloud.finish_upload(&session).await.is_err());
        }
        peer.control(Some("final-failure")).await;
        let final_part = vec![7; (size - session.confirmed_offset) as usize];
        session = cloud
            .upload_chunk(&session, session.confirmed_offset, &final_part)
            .await
            .unwrap();
        if protocol == "Dropbox" {
            session = cloud.finish_upload(&session).await.unwrap();
        }
        assert!(session.status == Status::Uncertain);
        let before = peer.control(None).await["calls"].as_array().unwrap().len();
        peer.control(Some("")).await;
        session = cloud.query_upload(&session).await.unwrap();
        if protocol == "GoogleDrive" {
            assert!(session.status == Status::Completed);
            assert_eq!(session.confirmed_offset, size);
            assert!(cloud.finish_upload(&session).await.unwrap().status == Status::Completed);
        } else {
            assert!(session.status == Status::Uncertain);
            assert!(cloud.finish_upload(&session).await.is_err());
        }
        let after = peer.control(None).await["calls"].as_array().unwrap().len();
        assert_eq!(after, before + 1, "query must not replay a final write");
        let cancel = cloud
            .start_upload(
                &Path {
                    path: "/cancel.bin".into(),
                    reference: None,
                },
                100,
            )
            .await
            .unwrap();
        cloud.cancel_upload(&cancel).unwrap();
        assert!(cloud.query_upload(&cancel).await.is_err());
        assert!(
            peer.control(None).await["failures"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
#[tokio::test]
async fn cloud_pagination_retry_redirect_credentials_and_partial_reads_are_bounded() {
    for protocol in ["GoogleDrive", "Dropbox"] {
        let peer = Peer::start();
        let root = tempfile::tempdir().unwrap();
        let cloud = peer.cloud(protocol, root.path());
        peer.control(Some("cursor-cycle")).await;
        assert!(cloud.list("/", None).await.is_err());
        peer.control(Some("duplicate-id")).await;
        assert!(cloud.list("/", None).await.is_err());
        peer.control(Some("read-retry")).await;
        let selected = selected(&cloud, "B", "R");
        let result = cloud.stat("/same.txt", Some(&selected)).await;
        if protocol == "GoogleDrive" {
            assert!(result.is_err());
        } else {
            result.unwrap();
        }
        if protocol == "GoogleDrive" {
            peer.control(Some("cdn")).await;
            let (result, data) = download(&cloud, "/same.txt", 7, Some(&selected)).await;
            result.unwrap();
            assert_eq!(data, b"payload");
            peer.control(Some("evil-redirect")).await;
            assert!(
                download(&cloud, "/same.txt", 7, Some(&selected))
                    .await
                    .0
                    .is_err()
            );
        } else {
            peer.control(Some("partial-download")).await;
            let before = peer.control(None).await["calls"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["path"] == "/2/files/download")
                .count();
            let (result, data) = download(&cloud, "/same.txt", 7, Some(&selected)).await;
            assert!(result.is_err());
            assert_eq!(data, b"pay");
            let after = peer.control(None).await["calls"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| c["path"] == "/2/files/download")
                .count();
            assert_eq!(
                after,
                before + 1,
                "a partially delivered read must never be replayed"
            );
        }
        assert!(
            peer.control(None).await["failures"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}
#[test]
fn cloud_headers_use_utf16_escapes_and_path_reference_transforms_preserve_selected_ancestors() {
    let path = serde_json::to_value(Path {
        path: "/x".into(),
        reference: Some(json!({"id":"F"})),
    })
    .unwrap();
    assert_eq!(
        path["reference"],
        json!({"id":"F","parentId":"","ancestorId":"","ancestorPath":"","content":null})
    );
    assert_eq!(boolean(&json!("true")), Some(true));
    assert_eq!(boolean(&json!("false")), Some(false));
    assert_eq!(boolean(&json!("TRUE")), None);
    let value = json!({"path":"/文档/é 😀.txt"});
    let encoded = dropbox_header(&value);
    assert!(encoded.bytes().all(|b| (32..=126).contains(&b)));
    assert_eq!(serde_json::from_str::<Value>(&encoded).unwrap(), value);
    assert_eq!(
        for_path(
            Some(&json!({"id":"F","parentId":"P"})),
            "/old",
            "/new",
            false
        ),
        Some(json!({"ancestorId":"P","ancestorPath":"/"}))
    );
    assert_eq!(
        for_path(Some(&json!({"id":"D"})), "/dir", "/dir/new", true),
        Some(json!({"ancestorId":"D","ancestorPath":"/dir"}))
    );
}

async fn contract_call(
    input: Value,
    current: &mut Option<Cloud>,
    sessions: &mut std::collections::BTreeMap<String, UploadSession>,
    directory: &std::path::Path,
    serial: &mut u64,
) -> Result<Value> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let operation = input["op"]
        .as_str()
        .context("contract operation required")?;
    if operation == "init" {
        let protocol = input["config"]["protocol"]
            .as_str()
            .context("provider required")?;
        let store = Storage::cloud_fixture(directory, protocol);
        let mut cloud = Cloud::new(protocol, &input["config"]["extras"], store)?;
        cloud.peer = Some(Url::parse(
            input["base"].as_str().context("fixture base required")?,
        )?);
        *current = Some(cloud);
        return Ok(json!(true));
    }
    let cloud = current
        .as_ref()
        .context("initialize contract client first")?;
    let path: Path =
        serde_json::from_value(input.get("path").cloned().unwrap_or(json!({"path":"/"})))?;
    let bytes = || -> Result<Vec<u8>> {
        Ok(STANDARD.decode(input["bytes"].as_str().context("bytes required")?)?)
    };
    let mut new_session = None;
    let result = match operation {
        "list" => serde_json::to_value(cloud.list(&path.path, path.reference.as_ref()).await?)?,
        "manifest" => json!(cloud.content_manifest_exists().await?),
        "stat" => serde_json::to_value(cloud.stat(&path.path, path.reference.as_ref()).await?)?,
        "capabilities" => serde_json::to_value(cloud.advanced_capabilities(&path).await?)?,
        "download" => {
            let (result, bytes) = download(
                cloud,
                &path.path,
                input["size"].as_i64().context("size required")?,
                path.reference.as_ref(),
            )
            .await;
            result?;
            json!(STANDARD.encode(bytes))
        }
        "upload" => json!(upload(cloud, &path.path, &bytes()?, path.reference.as_ref()).await?),
        "mkdir" | "create" | "delete" | "rename" | "move" => {
            let destination = if operation == "move" {
                input["destination"]["path"].as_str().unwrap_or("")
            } else {
                input["destination"].as_str().unwrap_or("")
            };
            json!(
                cloud
                    .mutate(
                        &format!("/{operation}"),
                        &path.path,
                        destination,
                        input["directory"].as_bool().unwrap_or(false),
                        path.reference.as_ref(),
                        input["destination"].get("reference")
                    )
                    .await?
            )
        }
        "upload-start" => {
            new_session = Some(
                cloud
                    .start_upload(&path, input["size"].as_i64().context("size required")?)
                    .await?,
            );
            Value::Null
        }
        "upload-query" | "upload-chunk" | "upload-finish" | "upload-cancel" => {
            let handle = input["handle"].as_str().context("handle required")?;
            let session = sessions
                .get(handle)
                .context(ResourceUnavailable("not an upload handle"))?;
            let next = match operation {
                "upload-query" => cloud.query_upload(session).await?,
                "upload-chunk" => {
                    cloud
                        .upload_chunk(
                            session,
                            input["offset"].as_i64().context("offset required")?,
                            &bytes()?,
                        )
                        .await?
                }
                "upload-finish" => cloud.finish_upload(session).await?,
                _ => {
                    cloud.cancel_upload(session)?;
                    let mut next = session.clone();
                    next.status = Status::Cancelled;
                    next
                }
            };
            let state = next.state(handle);
            sessions.insert(handle.into(), next);
            state
        }
        "versions" => cloud.versions(&path, input["cursor"].as_str()).await?,
        "version-read" => {
            let version = serde_json::from_value(input["version"].clone())?;
            let (tx, mut rx) = mpsc::channel(1);
            let read = async {
                let result = cloud.read_version(&version, &tx).await;
                drop(tx);
                result
            };
            let consume = async {
                let mut bytes = Vec::new();
                while let Some(part) = rx.recv().await {
                    bytes.extend(part?.0);
                }
                Ok::<_, anyhow::Error>(bytes)
            };
            let (_, bytes) = tokio::try_join!(read, consume)?;
            json!(STANDARD.encode(bytes))
        }
        "version-restore" => serde_json::to_value(
            cloud
                .restore_version(
                    &serde_json::from_value(input["version"].clone())?,
                    input["confirmed"].as_bool().unwrap_or(false),
                )
                .await?,
        )?,
        "shares" => cloud.shares(&path, input["cursor"].as_str()).await?,
        "share-create" => serde_json::to_value(
            cloud
                .create_share(
                    &path,
                    &serde_json::from_value(input["request"].clone())?,
                    input["confirmed"].as_bool().unwrap_or(false),
                    &tokio_util::sync::CancellationToken::new(),
                )
                .await?,
        )?,
        "share-revoke" => {
            cloud
                .revoke_share(&serde_json::from_value(input["share"].clone())?)
                .await?;
            json!({})
        }
        "owner" => json!(cloud.store.upload_owner()?),
        "persistence-save" => {
            let session = sessions
                .get(input["handle"].as_str().context("handle required")?)
                .context(ResourceUnavailable("not an upload handle"))?;
            cloud.store.save_upload(
                input["taskKey"].as_i64().context("task key required")?,
                &input["reference"],
                session,
            )?;
            json!(true)
        }
        "persistence-load" => {
            if let Some(value) = cloud.store.load_upload(
                input["taskKey"].as_i64().context("task key required")?,
                &input["reference"],
            )? {
                new_session = Some(cloud.query_upload(&value).await?);
            }
            Value::Null
        }
        "persistence-delete" => {
            cloud.store.delete_upload(
                input["taskKey"].as_i64().context("task key required")?,
                &input["reference"],
            )?;
            json!(true)
        }
        _ => anyhow::bail!("unknown contract operation"),
    };
    if let Some(session) = new_session {
        *serial += 1;
        let handle = serial.to_string();
        let state = session.state(&handle);
        sessions.insert(handle, session);
        Ok(state)
    } else {
        Ok(result)
    }
}
#[tokio::test]
#[ignore = "test-only bridge for tools/cloud_parity.py"]
async fn contract_bridge() {
    if std::env::var_os("FOLDERSPAN_CLOUD_CONTRACT_BRIDGE").is_none() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let directory = std::env::var_os("FOLDERSPAN_CLOUD_CONTRACT_STATE")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.path().to_path_buf());
    let mut cloud = None;
    let mut sessions = std::collections::BTreeMap::new();
    let mut serial = 0;
    let stdin = std::io::stdin();
    let mut reader = stdin.lock();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).unwrap() == 0 {
            break;
        }
        let input: Value = serde_json::from_str(&line).unwrap();
        if input["op"] == "quit" {
            break;
        }
        let reply =
            match contract_call(input, &mut cloud, &mut sessions, &directory, &mut serial).await {
                Ok(value) => json!({"status":200,"value":value}),
                Err(error) => {
                    json!({"status":crate::management::reply::Reply::from_error(error).status})
                }
            };
        println!("@CLOUD@{reply}");
    }
    if let Some(cloud) = cloud {
        cloud.store.finish_cleanup().await;
    }
}

#[tokio::test]
async fn cloud_final_transport_disconnect_keeps_queryable_state_without_replaying() {
    for protocol in ["GoogleDrive", "Dropbox"] {
        let peer = Peer::start();
        let root = tempfile::tempdir().unwrap();
        let cloud = peer.cloud(protocol, root.path());
        let session = cloud
            .start_upload(
                &Path {
                    path: "/lost-response".into(),
                    reference: None,
                },
                7,
            )
            .await
            .unwrap();
        peer.control(Some("final-disconnect")).await;
        let mut result = cloud.upload_chunk(&session, 0, b"payload").await.unwrap();
        if protocol == "Dropbox" {
            result = cloud.finish_upload(&result).await.unwrap();
        }
        assert!(result.status == Status::Uncertain);
        let state = peer.control(None).await;
        assert!(state["failures"].as_array().unwrap().is_empty());
        let final_writes = state["calls"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| {
                if protocol == "Dropbox" {
                    c["path"] == "/2/files/upload_session/finish"
                } else {
                    c["method"] == "PUT" && c["size"] == 7
                }
            })
            .count();
        assert_eq!(
            final_writes, 1,
            "a lost response cannot trigger a repeated final write"
        );
        peer.control(Some("")).await;
        let queried = cloud.query_upload(&result).await.unwrap();
        assert!(
            queried.status
                == if protocol == "GoogleDrive" {
                    Status::Completed
                } else {
                    Status::Uncertain
                }
        );
    }
}

#[tokio::test]
async fn cloud_history_pages_bind_revisions_require_confirmation_and_verify_restored_bytes() {
    for protocol in ["GoogleDrive", "Dropbox"] {
        let peer = Peer::start();
        let directory = tempfile::tempdir().unwrap();
        let cloud = peer.cloud(protocol, directory.path());
        let path = Path {
            path: "/same.txt".into(),
            reference: Some(selected(&cloud, "B", "R")),
        };
        let page = cloud.versions(&path, None).await.unwrap();
        let version: crate::storage::remote::advanced::Version =
            serde_json::from_value(page["entries"][0].clone()).unwrap();
        let second = cloud
            .versions(&path, page["nextCursor"].as_str())
            .await
            .unwrap();
        assert!(second["nextCursor"].is_null());
        let mut wrong = version.clone();
        wrong.connection_binding = "other".into();
        let (tx, _rx) = mpsc::channel(1);
        assert!(cloud.read_version(&wrong, &tx).await.is_err());
        assert!(cloud.restore_version(&version, false).await.is_err());
        let result = cloud.restore_version(&version, true).await.unwrap();
        assert_eq!(result.size, 8);
        let (result, data) = download(&cloud, &path.path, 8, path.reference.as_ref()).await;
        result.unwrap();
        assert_eq!(data, b"previous");
        peer.control(Some("restore-wrong-checksum")).await;
        assert!(cloud.restore_version(&version, true).await.is_err());
        assert!(
            peer.control(None).await["failures"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn cloud_native_shares_keep_owner_bindings_and_compensate_only_identified_new_grants() {
    use crate::storage::remote::advanced::{Share, ShareRequest};
    use tokio_util::sync::CancellationToken;
    for protocol in ["GoogleDrive", "Dropbox"] {
        let peer = Peer::start();
        let directory = tempfile::tempdir().unwrap();
        let cloud = peer.cloud(protocol, directory.path());
        let path = Path {
            path: "/same.txt".into(),
            reference: Some(selected(&cloud, "B", "R")),
        };
        let role = if protocol == "GoogleDrive" {
            "reader"
        } else {
            "viewer"
        };
        let request: ShareRequest =
            serde_json::from_value(json!({"kind":"LINK","role":role})).unwrap();
        let link = cloud
            .create_share(&path, &request, true, &CancellationToken::new())
            .await
            .unwrap();
        let mut wrong = link.clone();
        wrong.connection_binding = "other".into();
        assert!(cloud.revoke_share(&wrong).await.is_err());
        cloud.revoke_share(&link).await.unwrap();
        let invite: ShareRequest = serde_json::from_value(
            json!({"kind":"INVITATION","role":role,"recipient":"Guest@Example.test"}),
        )
        .unwrap();
        let share = cloud
            .create_share(&path, &invite, true, &CancellationToken::new())
            .await
            .unwrap();
        assert!(
            cloud
                .create_share(&path, &invite, true, &CancellationToken::new())
                .await
                .is_err()
        );
        cloud.revoke_share(&share).await.unwrap();
        peer.control(Some("share-wrong-role")).await;
        assert!(
            cloud
                .create_share(&path, &request, true, &CancellationToken::new())
                .await
                .is_err()
        );
        peer.control(Some("")).await;
        let mut cursor = None::<String>;
        loop {
            let page = cloud.shares(&path, cursor.as_deref()).await.unwrap();
            let entries: Vec<Share> = serde_json::from_value(page["entries"].clone()).unwrap();
            assert!(
                entries
                    .iter()
                    .all(|s| s.kind != crate::storage::remote::advanced::ShareKind::Link)
            );
            if let Some(next) = page["nextCursor"].as_str() {
                cursor = Some(next.into());
            } else {
                break;
            }
        }
        cloud.store.finish_cleanup().await;
        assert!(
            peer.control(None).await["failures"]
                .as_array()
                .unwrap()
                .is_empty()
        );
    }
}

#[tokio::test]
async fn legacy_dropbox_manifest_reads_native_root_revision_and_bounded_body() {
    let peer = Peer::start();
    let root = tempfile::tempdir().unwrap();
    let cloud = peer.cloud("Dropbox", root.path());
    assert!(!cloud.content_manifest_exists().await.unwrap());
    for mode in ["manifest-present", "manifest-empty", "manifest-retry"] {
        peer.control(Some(mode)).await;
        assert!(cloud.content_manifest_exists().await.unwrap(), "{mode}");
    }
    peer.control(Some("manifest-invalid-revision")).await;
    assert_eq!(
        crate::management::reply::Reply::from_error(
            cloud.content_manifest_exists().await.unwrap_err()
        )
        .status,
        400
    );
    peer.control(Some("manifest-oversized")).await;
    assert_eq!(
        crate::management::reply::Reply::from_error(
            cloud.content_manifest_exists().await.unwrap_err()
        )
        .status,
        409
    );
    peer.control(Some("manifest-permission")).await;
    assert_eq!(
        crate::management::reply::Reply::from_error(
            cloud.content_manifest_exists().await.unwrap_err()
        )
        .status,
        500
    );
    assert_eq!(peer.control(None).await["failures"], json!([]));
    cloud.store.finish_cleanup().await;
}

use super::*;
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

#[derive(Default)]
struct Dav {
    entries: Mutex<BTreeMap<String, Option<Bytes>>>,
    object_writes: AtomicUsize,
    commit_writes: AtomicUsize,
    lose_commit_reply: AtomicBool,
    changed_root: AtomicBool,
}

async fn fixture(State(server): State<Arc<Dav>>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let path = parts.uri.path().trim_end_matches('/');
    match parts.method.as_str() {
        "PROPFIND" => {
            let depth = parts.headers.get("depth").and_then(|v| v.to_str().ok());
            let entries = server.entries.lock().unwrap();
            if !entries.contains_key(path) {
                return StatusCode::NOT_FOUND.into_response();
            }
            let children = format!("{path}/");
            let mut result = String::from(r#"<d:multistatus xmlns:d="DAV:">"#);
            for (candidate, value) in &*entries {
                if candidate != path
                    && !(depth == Some("1")
                        && candidate
                            .strip_prefix(&children)
                            .is_some_and(|suffix| !suffix.contains('/')))
                {
                    continue;
                }
                let (collection, size) = value
                    .as_ref()
                    .map_or(("<d:collection/>", 0), |b| ("", b.len()));
                let resource = if candidate == "/dav" && server.changed_root.load(Ordering::SeqCst)
                {
                    "/replaced"
                } else {
                    candidate
                };
                result.push_str(&format!(
                    "<d:response><d:href>{candidate}</d:href><d:propstat><d:prop>+                     <d:resourcetype>{collection}</d:resourcetype>+                     <d:resource-id><d:href>urn:test:{resource}</d:href></d:resource-id>+                     <d:getcontentlength>{size}</d:getcontentlength><d:getetag>\"testing\"</d:getetag>+                     </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
                ));
            }
            result.push_str("</d:multistatus>");
            (StatusCode::MULTI_STATUS, result).into_response()
        }
        "GET" => server
            .entries
            .lock()
            .unwrap()
            .get(path)
            .and_then(|bytes| bytes.clone())
            .map(|bytes| Response::new(Body::from(bytes)))
            .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response()),
        "MKCOL" => {
            server
                .entries
                .lock()
                .unwrap()
                .entry(path.to_owned())
                .or_insert(None);
            StatusCode::CREATED.into_response()
        }
        "PUT" => {
            let bytes = to_bytes(body, 4 * 1024 * 1024).await.unwrap();
            let mut entries = server.entries.lock().unwrap();
            if path.ends_with(".object") || path.ends_with(".commit") {
                assert_eq!(parts.headers.get(header::IF_NONE_MATCH).unwrap(), "*");
                if entries.contains_key(path) {
                    return StatusCode::PRECONDITION_FAILED.into_response();
                }
                if path.ends_with(".object") {
                    server.object_writes.fetch_add(1, Ordering::SeqCst);
                } else {
                    server.commit_writes.fetch_add(1, Ordering::SeqCst);
                }
            }
            entries.insert(path.to_owned(), Some(bytes));
            if path.ends_with(".commit") && server.lose_commit_reply.swap(false, Ordering::SeqCst) {
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            } else {
                StatusCode::CREATED.into_response()
            }
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn host(root: &FilePath) -> super::super::Host {
    super::super::Host {
        cache_root: root.join("content-stages"),
        files: Arc::new(crate::storage::files::FilePolicy {
            private: vec![root.to_owned()],
        }),
    }
}

fn new_handle(session: &Arc<Session>, store: &Arc<Storage>, root: &FilePath) -> Result<String> {
    let response = super::super::open(session, store, host(root))?;
    Ok(serde_json::from_slice::<Value>(&response.body)?["id"]
        .as_str()
        .unwrap()
        .to_owned())
}

async fn password_operation(
    op: &str,
    input: Value,
    session: &Arc<Session>,
    store: &Arc<Storage>,
    root: &FilePath,
) -> Result<Value> {
    let response = super::super::handle(
        "POST",
        &format!("/api/web-ui/platform/storage/content/{op}"),
        serde_json::to_vec(&input)?,
        session,
        store,
        host(root),
        true,
    )
    .await?;
    Ok(serde_json::from_slice(&response.body)?)
}

fn access(handle: &str, config: &Value) -> Result<DownloadContentAccess> {
    Ok(serde_json::from_value(
        json!({"handle":handle, "config":config}),
    )?)
}

#[tokio::test]
async fn encrypted_download_rebinds_to_the_original_location_and_verifies_a_lost_commit()
-> Result<()> {
    let data = tempfile::tempdir()?;
    let root = &crate::config::canonical_path(data.path())?;
    let store = Storage::load(root)?;
    let session = Session::new(root)?;
    let handle = new_handle(&session, &store, root)?;
    let server = Arc::new(Dav::default());
    server.entries.lock().unwrap().insert("/dav".into(), None);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let config = json!({
        "protocol":"WebDav", "host":format!("http://{}/dav/", listener.local_addr()?),
        "username":"fixture", "password":"fixture", "pathSeparator":"/",
    });
    let stop = CancellationToken::new();
    let worker = tokio::spawn({
        let router = Router::new().fallback(fixture).with_state(server.clone());
        let stop = stop.clone();
        async move {
            axum::serve(listener, router)
                .with_graceful_shutdown(stop.cancelled_owned())
                .await
        }
    });
    let password = "test-locations-password";
    let location = password_operation(
        "setup-password",
        json!({
            "handle":handle, "config":config, "password":password,
        }),
        &session,
        &store,
        root,
    )
    .await?;
    let mut config = config;
    config["extras"] = json!({"contentEncryption":location});
    let (binding, id) =
        DownloadContentBinding::bind(&session, &store, access(&handle, &config)?, "/").await?;
    assert!(binding.directory_names().await?.is_empty());
    let sealed = root.join("encrypted-payload.bin");
    let source = root.join("payload.bin");
    let bytes: Vec<u8> = (0..(2 * 1024 * 1024 + 3))
        .map(|i| (i % 251) as u8)
        .collect();
    std::fs::write(&source, &bytes)?;
    assert!(
        binding
            .prepare("fixture.dat", &source, &sealed, bytes.len() as u64, [0; 32])
            .await
            .is_err()
    );
    assert!(!sealed.exists());
    std::fs::write(&sealed, b"previous attempt")?;
    assert!(
        binding
            .prepare(
                "fixture.dat",
                &source,
                &sealed,
                bytes.len() as u64,
                Sha256::digest(&bytes).into(),
            )
            .await
            .is_err()
    );
    assert_eq!(std::fs::read(&sealed)?, b"previous attempt");
    let sealed = root.join("encrypted-retry.bin");
    let receipt = binding
        .prepare(
            "fixture.dat",
            &source,
            &sealed,
            bytes.len() as u64,
            Sha256::digest(&bytes).into(),
        )
        .await?;
    let receipt: EncryptedDownloadReceipt = serde_json::from_slice(&serde_json::to_vec(&receipt)?)?;
    password_operation(
        "lock",
        json!({"handle":handle,"config":config}),
        &session,
        &store,
        root,
    )
    .await?;
    assert!(binding.closed().is_cancelled());
    assert!(
        binding
            .publish("fixture.dat", &sealed, &receipt)
            .await
            .is_err()
    );
    assert_eq!(server.object_writes.load(Ordering::SeqCst), 0);
    let renewed = Session::new(root)?;
    assert!(
        DownloadContentBinding::bind(&renewed, &store, access(&handle, &config)?, "/")
            .await
            .is_err()
    );
    let renewed_handle = new_handle(&renewed, &store, root)?;
    assert!(
        DownloadContentBinding::bind(&renewed, &store, access(&renewed_handle, &config)?, "/")
            .await
            .is_err()
    );
    password_operation(
        "unlock-password",
        json!({
            "handle": renewed_handle, "config":config, "password":password,
        }),
        &renewed,
        &store,
        root,
    )
    .await?;
    let (binding, renewed_id) =
        DownloadContentBinding::bind(&renewed, &store, access(&renewed_handle, &config)?, "/")
            .await?;
    assert_eq!(id, renewed_id);
    server.changed_root.store(true, Ordering::SeqCst);
    assert!(
        binding
            .publish("fixture.dat", &sealed, &receipt)
            .await
            .is_err()
    );
    server.changed_root.store(false, Ordering::SeqCst);
    server.lose_commit_reply.store(true, Ordering::SeqCst);
    assert_eq!(
        binding.publish("fixture.dat", &sealed, &receipt).await?,
        DownloadContentOutcome::NeedsVerification,
    );
    assert_eq!(server.object_writes.load(Ordering::SeqCst), 1);
    assert_eq!(server.commit_writes.load(Ordering::SeqCst), 1);

    renewed.close_wait().await;
    drop(binding);
    std::fs::remove_file(&sealed)?;
    let restored = Session::new(root)?;
    let restored_handle = new_handle(&restored, &store, root)?;
    password_operation(
        "unlock-password",
        json!({
            "handle": restored_handle, "config":config, "password":password,
        }),
        &restored,
        &store,
        root,
    )
    .await?;
    let (binding, restored_id) =
        DownloadContentBinding::bind(&restored, &store, access(&restored_handle, &config)?, "/")
            .await?;
    assert_eq!(id, restored_id);
    assert_eq!(
        binding.publish("fixture.dat", &sealed, &receipt).await?,
        DownloadContentOutcome::Completed
    );
    assert_eq!(binding.directory_names().await?, vec!["fixture.dat"]);
    assert_eq!(server.object_writes.load(Ordering::SeqCst), 1);
    assert_eq!(server.commit_writes.load(Ordering::SeqCst), 1);
    let existing = binding
        .prepare(
            "fixture.dat",
            &source,
            &sealed,
            bytes.len() as u64,
            Sha256::digest(&bytes).into(),
        )
        .await;
    assert!(
        existing
            .unwrap_err()
            .downcast_ref::<ContentError>()
            .is_some_and(|e| e.0 == ErrorCode::Conflict)
    );
    let ciphertext = server
        .entries
        .lock()
        .unwrap()
        .values()
        .flatten()
        .find(|value| value.starts_with(b"FSPANENC"))
        .unwrap()
        .clone();
    let authorized = binding.authorized()?;
    let mut plain = Vec::new();
    content_crypto::decrypt(
        &mut ciphertext.as_ref(),
        &mut plain,
        &authorized.key,
        &object_scope(&receipt.record.vault_id, &receipt.record.object_id)?,
        &mut || Ok(()),
    )?;
    assert_eq!(plain, bytes);
    restored.close_wait().await;
    session.close_wait().await;
    stop.cancel();
    worker.await??;
    Ok(())
}

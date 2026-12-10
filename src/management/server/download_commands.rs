use crate::{
    management::{
        reply::{Reply, ResourceUnavailable},
        session::Session,
        wire,
    },
    network::{download_source::DownloadSourceClient, peer::download::DownloadDevice},
    runtime::{
        access::Feature,
        downloads::{
            AdmissionConflict, ConflictMode, DestinationIssue, DirectoryIdentity, DownloadEndpoint,
            DownloadProgress, DownloadSourceInput, DownloadStore, DownloadTarget, DownloadTask,
            RemoteDestination, directory_identity, is_download_id, sibling_names,
        },
    },
    storage::{
        accounts::Storage,
        files::FilePolicy,
        remote::content::{DownloadContentAccess, DownloadContentBinding},
    },
};
use anyhow::{Result, ensure};
use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use std::{io::ErrorKind, path::Path, sync::Arc};
use zeroize::Zeroizing;

const ROOT: &str = "/api/web-ui/platform/downloads";
const PAGE_LIMIT: usize = 32;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Admission {
    request_id: String,
    target: DownloadTarget,
    source: DownloadSourceInput,
    start_immediately: bool,
    #[serde(default)]
    conflict_mode: ConflictMode,
    destination_handle: Option<String>,
    destination_content: Option<DownloadContentAccess>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DestinationRequest {
    file_name: Option<String>,
    #[serde(default)]
    keep_both: bool,
    #[serde(default)]
    overwrite: bool,
    destination_handle: Option<String>,
    destination_content: Option<DownloadContentAccess>,
}

pub(super) struct DestinationAccess<'a> {
    pub session: &'a Arc<Session>,
    pub allows_credentials: bool,
    pub storage: Option<&'a Arc<Storage>>,
}

impl DestinationAccess<'_> {
    async fn open_remote(
        &self,
        target: &DownloadTarget,
        handle: Option<String>,
        content: Option<DownloadContentAccess>,
    ) -> Result<(RemoteDestination, String)> {
        require_protected(self.allows_credentials)?;
        target.validate()?;
        match (&target.endpoint, handle.as_deref(), content) {
            (DownloadEndpoint::Network { directory_id, .. }, Some(handle), None) => {
                DownloadStore::check_network_binding(
                    self.session,
                    handle,
                    &target.directory,
                    directory_id.as_deref(),
                )
                .await
            }
            (
                DownloadEndpoint::Network {
                    directory_id: None, ..
                },
                None,
                Some(content),
            ) => {
                let storage = self.storage.ok_or(ResourceUnavailable(
                    "download password context is unavailable",
                ))?;
                let (binding, identity) =
                    DownloadContentBinding::bind(self.session, storage, content, &target.directory)
                        .await?;
                Ok((RemoteDestination::Encrypted(binding), identity))
            }
            (DownloadEndpoint::Device { .. }, Some(handle), None) => {
                let (binding, identity) =
                    DownloadDevice::bind(self.session, handle, &target.directory).await?;
                Ok((RemoteDestination::Device(binding), identity))
            }
            _ => Err(
                ResourceUnavailable("download destination requires an authorized connection")
                    .into(),
            ),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status<'a> {
    id: &'a str,
    target: DownloadTarget,
    progress: &'a DownloadProgress,
    destination_issue: Option<DestinationIssue>,
    confirmed_bytes: Option<u64>,
    total_bytes: Option<u64>,
    confirmed_segments: usize,
}

impl<'a> From<&'a DownloadTask> for Status<'a> {
    fn from(task: &'a DownloadTask) -> Self {
        let checkpoint = task.checkpoint.as_ref();
        let ready_size = match task.progress {
            DownloadProgress::ReadyToDeliver { size, .. }
            | DownloadProgress::NeedsDestination { size, .. }
            | DownloadProgress::Publishing { size, .. }
            | DownloadProgress::NeedsVerification { size, .. } => Some(size),
            _ => None,
        };
        Self {
            id: &task.id,
            target: task.destination(),
            progress: &task.progress,
            destination_issue: task.destination_issue,
            confirmed_bytes: ready_size.or_else(|| {
                checkpoint.map(|point| {
                    point
                        .ranges
                        .iter()
                        .map(|range| range.last - range.first + 1)
                        .sum()
                })
            }),
            total_bytes: ready_size.or_else(|| checkpoint.map(|point| point.length)),
            confirmed_segments: checkpoint.map_or(0, |point| point.ranges.len()),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Page<'a> {
    tasks: Vec<Status<'a>>,
    next_after: Option<&'a str>,
}

pub(super) async fn probe_source(
    client: &DownloadSourceClient,
    method: &str,
    body: Vec<u8>,
    session: &Session,
    allows_credentials: bool,
) -> Reply {
    if method != "POST" {
        return Reply::error(404, "not_found", "download command not found");
    }
    #[derive(Serialize)]
    struct Probe {
        status: u16,
        size: Option<u64>,
    }
    let body = Zeroizing::new(body);
    let result: Result<Probe> = async {
        require_protected(allows_credentials)?;
        session.access.require(Feature::OutboundHttp)?;
        let source: DownloadSourceInput = serde_json::from_slice(&body)?;
        let (url, headers) = source.request()?;
        let response = tokio::time::timeout(
            std::time::Duration::from_secs(12),
            client.get(url, &headers, Some(0..=0), None),
        )
        .await
        .map_err(|_| ResourceUnavailable("download connection timed out"))??;
        let size = match response.status().as_u16() {
            206 => crate::network::download_source::response_range(&response)
                .filter(|(first, last, _)| *first == 0 && *last == 0)
                .map(|(_, _, size)| size),
            200..=299 => response.content_length(),
            _ => None,
        };
        Ok(Probe {
            status: response.status().as_u16(),
            size,
        })
    }
    .await;
    match result {
        Ok(probe) => Reply::json(probe),
        Err(error) => Reply::from_error(error),
    }
}

pub(super) async fn handle(
    downloads: &DownloadStore,
    files: &FilePolicy,
    method: &str,
    request_path: &str,
    body: Vec<u8>,
    access: DestinationAccess<'_>,
) -> Reply {
    let body = Zeroizing::new(body);
    let result = command(downloads, files, method, request_path, &body, &access).await;
    match result {
        Ok(reply) if reply.body.len() <= wire::BODY_LIMIT => reply,
        Ok(_) => Reply::error(
            409,
            "capacity",
            "download status exceeds the response limit",
        ),
        Err(error) if error.is::<AdmissionConflict>() => Reply::error(
            409,
            "admission_conflict",
            "download request ID already identifies different input",
        ),
        Err(error) => Reply::from_error(error),
    }
}

async fn command(
    downloads: &DownloadStore,
    files: &FilePolicy,
    method: &str,
    request_path: &str,
    body: &[u8],
    access: &DestinationAccess<'_>,
) -> Result<Reply> {
    let session = access.session;
    ensure!(
        !session.cancel.is_cancelled(),
        std::io::Error::from(ErrorKind::PermissionDenied)
    );
    session.access.require(Feature::OutboundHttp)?;
    let owner = session
        .credential_id()
        .ok_or_else(|| std::io::Error::from(ErrorKind::PermissionDenied))?;
    let (path, query) = request_path.split_once('?').unwrap_or((request_path, ""));
    if path == ROOT {
        return match method {
            "GET" => {
                ensure!(body.is_empty(), "unexpected download command body");
                list(downloads, owner, query)
            }
            "POST" if query.is_empty() => {
                require_protected(access.allows_credentials)?;
                let request: Admission = serde_json::from_slice(body)?;
                let target = request.target;
                let task = if !matches!(target.endpoint, DownloadEndpoint::Local) {
                    let (binding, identity) = access
                        .open_remote(
                            &target,
                            request.destination_handle,
                            request.destination_content,
                        )
                        .await?;
                    let task = downloads.admit_destination_source(
                        owner,
                        &request.request_id,
                        target,
                        request.start_immediately,
                        request.source,
                        (None, Some(identity.clone()), request.conflict_mode),
                    )?;
                    if matches!(
                        task.progress,
                        DownloadProgress::WaitingToStart | DownloadProgress::Queued
                    ) {
                        downloads.bind_remote_destination(
                            owner, &task.id, session, binding, &identity, None,
                        )?;
                    }
                    task
                } else {
                    ensure!(
                        request.destination_handle.is_none()
                            && request.destination_content.is_none(),
                        "unexpected download destination binding"
                    );
                    let (_, directory) = authorize_target(files, session, &target)?;
                    downloads.admit_destination_source(
                        owner,
                        &request.request_id,
                        target,
                        request.start_immediately,
                        request.source,
                        (Some(directory), None, request.conflict_mode),
                    )?
                };
                Ok(Reply::json(Status::from(&task)))
            }
            _ => Ok(Reply::error(404, "not_found", "download command not found")),
        };
    }
    ensure!(query.is_empty(), "unexpected download command query");
    let (id, action) = path
        .strip_prefix(ROOT)
        .and_then(|suffix| suffix.strip_prefix('/'))
        .map(|suffix| suffix.split_once('/').unwrap_or((suffix, "")))
        .ok_or_else(|| std::io::Error::from(ErrorKind::NotFound))?;
    ensure!(is_download_id(id), "invalid download task identity");
    let task = downloads
        .get(owner, id)
        .ok_or_else(|| std::io::Error::from(ErrorKind::NotFound))?;
    if (method, action) == ("GET", "") {
        ensure!(body.is_empty(), "unexpected download command body");
        return Ok(Reply::json(Status::from(&task)));
    }
    if method != "POST" {
        return Ok(Reply::error(404, "not_found", "download command not found"));
    }
    if !matches!(
        action,
        "source" | "destination" | "start" | "resume" | "restart"
    ) {
        ensure!(body.is_empty(), "unexpected download command body");
    }
    match action {
        "start" | "resume" => {
            let request = destination_request(body)?;
            ensure!(
                request.file_name.is_none() && !request.keep_both && !request.overwrite,
                "unexpected destination name"
            );
            authorize_destination(downloads, files, access, &task, request).await?;
            if !matches!(
                task.progress,
                DownloadProgress::ReadyToDeliver { .. }
                    | DownloadProgress::NeedsDestination { .. }
                    | DownloadProgress::NeedsVerification { .. }
            ) {
                downloads.queue_download(owner, id)?;
            }
        }
        "pause" => downloads.pause_download(owner, id)?,
        "cancel" => downloads.cancel_download(owner, id)?,
        "restart" => {
            ensure!(
                task.progress == DownloadProgress::NeedsRestart,
                "download does not require a restart"
            );
            let request = destination_request(body)?;
            ensure!(
                request.file_name.is_none() && !request.keep_both && !request.overwrite,
                "unexpected destination name"
            );
            authorize_destination(downloads, files, access, &task, request).await?;
            downloads.restart_download(owner, id)?;
        }
        "source" => {
            require_protected(access.allows_credentials)?;
            match task.target.endpoint {
                DownloadEndpoint::Network { .. } => session.access.require(Feature::Storage)?,
                DownloadEndpoint::Device { .. } => session.access.require(Feature::Devices)?,
                DownloadEndpoint::Local => {
                    authorize_target(files, session, &task.destination())?;
                }
            }
            downloads.save_source(owner, id, serde_json::from_slice(body)?)?;
        }
        "destination" => {
            authorize_destination(downloads, files, access, &task, destination_request(body)?)
                .await?;
        }
        _ => return Ok(Reply::error(404, "not_found", "download command not found")),
    }
    let updated = downloads
        .get(owner, id)
        .ok_or_else(|| std::io::Error::from(ErrorKind::NotFound))?;
    Ok(Reply::json(Status::from(&updated)))
}

fn destination_request(body: &[u8]) -> Result<DestinationRequest> {
    if body.is_empty() {
        Ok(DestinationRequest::default())
    } else {
        Ok(serde_json::from_slice(body)?)
    }
}

async fn authorize_destination(
    downloads: &DownloadStore,
    files: &FilePolicy,
    access: &DestinationAccess<'_>,
    task: &DownloadTask,
    request: DestinationRequest,
) -> Result<()> {
    let session = access.session;
    let owner = session
        .credential_id()
        .ok_or_else(|| std::io::Error::from(ErrorKind::PermissionDenied))?;
    ensure!(
        !request.keep_both || !request.overwrite && request.file_name.is_none(),
        "choose one download destination name"
    );
    ensure!(
        !request.overwrite || request.file_name.is_none(),
        "choose one download destination name"
    );
    let mut target = task.destination();
    if !matches!(target.endpoint, DownloadEndpoint::Local) {
        ensure!(
            !request.overwrite,
            "download destination does not support replacement"
        );
        let (binding, identity) = access
            .open_remote(
                &target,
                request.destination_handle,
                request.destination_content,
            )
            .await?;
        let name = if request.keep_both {
            Some(
                binding
                    .available_name(&target.directory, sibling_names(&target.file_name))
                    .await?,
            )
        } else {
            request.file_name
        };
        downloads.bind_remote_destination(owner, &task.id, session, binding, &identity, name)
    } else {
        ensure!(
            request.destination_handle.is_none() && request.destination_content.is_none(),
            "unexpected download destination binding"
        );
        let (parent, directory) = authorize_target(files, session, &target)?;
        let name = if request.keep_both {
            Some(available_name(&parent, &target.file_name)?)
        } else {
            request.file_name
        };
        if let Some(name) = &name {
            target.file_name.clone_from(name);
            ensure!(
                authorize_target(files, session, &target)?.1 == directory,
                "download directory identity changed"
            );
        }
        if request.overwrite {
            require_protected(access.allows_credentials)?;
            downloads.authorize_local_replacement(owner, &task.id, directory)
        } else {
            downloads.authorize_local_destination(owner, &task.id, directory, name)
        }
    }
}

fn list(downloads: &DownloadStore, owner: &str, query: &str) -> Result<Reply> {
    let query = wire::query(query);
    ensure!(
        query
            .keys()
            .all(|key| matches!(key.as_str(), "after" | "limit")),
        "invalid download page"
    );
    let after = query.get("after").map(String::as_str).unwrap_or_default();
    ensure!(
        after.is_empty() || is_download_id(after),
        "invalid download cursor"
    );
    let limit = query
        .get("limit")
        .map(|limit| limit.parse::<usize>())
        .transpose()?
        .unwrap_or(PAGE_LIMIT);
    ensure!(
        (1..=PAGE_LIMIT).contains(&limit),
        "invalid download page size"
    );
    let tasks = downloads.list_after(owner, after, limit + 1);
    Ok(Reply::json(Page {
        tasks: tasks.iter().take(limit).map(Status::from).collect(),
        next_after: (tasks.len() > limit).then(|| tasks[limit - 1].id.as_str()),
    }))
}

fn require_protected(allows_credentials: bool) -> Result<()> {
    ensure!(
        allows_credentials,
        std::io::Error::from(ErrorKind::PermissionDenied)
    );
    Ok(())
}

fn authorize_target(
    files: &FilePolicy,
    session: &Session,
    target: &DownloadTarget,
) -> Result<(Dir, DirectoryIdentity)> {
    target.validate()?;
    if target.endpoint != DownloadEndpoint::Local {
        return Err(ResourceUnavailable(
            "download target requires a supported destination binding",
        )
        .into());
    }
    let path = Path::new(&target.directory).join(&target.file_name);
    let (parent, _) = files.download_parent(&path, &session.access)?;
    let identity = directory_identity(&parent)?;
    Ok((parent, identity))
}

fn available_name(parent: &Dir, original: &str) -> Result<String> {
    for name in sibling_names(original) {
        match parent.symlink_metadata(&name) {
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(name),
            Err(error) => return Err(error.into()),
        }
    }
    Err(ResourceUnavailable("no available download destination name").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::{Body, Bytes, to_bytes},
        extract::{Request, State},
        http::{StatusCode, header},
        response::{IntoResponse, Response},
    };
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::{
        collections::{BTreeMap, BTreeSet},
        sync::{
            Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::Duration,
    };
    use tokio_util::sync::CancellationToken;

    async fn handle(
        downloads: &DownloadStore,
        files: &FilePolicy,
        method: &str,
        path: &str,
        body: Vec<u8>,
        session: &Arc<Session>,
        allows_credentials: bool,
    ) -> Reply {
        super::handle(
            downloads,
            files,
            method,
            path,
            body,
            DestinationAccess {
                session,
                allows_credentials,
                storage: None,
            },
        )
        .await
    }

    #[test]
    fn keep_both_finds_a_distinct_sibling_without_touching_existing_files() -> Result<()> {
        use cap_std::ambient_authority;
        let directory = tempfile::tempdir()?;
        let parent = Dir::open_ambient_dir(directory.path(), ambient_authority())?;
        std::fs::write(directory.path().join("sample.zip"), b"existing")?;
        std::fs::write(directory.path().join("sample (2).zip"), b"another")?;
        assert_eq!(available_name(&parent, "sample.zip")?, "sample (3).zip");
        assert_eq!(
            std::fs::read(directory.path().join("sample.zip"))?,
            b"existing"
        );
        assert_eq!(std::fs::read_dir(directory.path())?.count(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn submitting_and_replacing_source_require_protected_transport() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let root = crate::config::canonical_path(directory.path())?;
        let downloads = DownloadStore::load(&root)?;
        let files = FilePolicy { private: vec![] };
        let session =
            Session::with_access(&root, crate::access::Access::Full, Some("owner".into()))?;
        let body = serde_json::to_vec(&serde_json::json!({
            "requestId":"req", "startImmediately":false,
            "target":{"endpoint":{"kind":"local"},"directory":root,"file_name":"sample.zip"},
            "source":{"url":"https://example.org/file"}
        }))?;
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                ROOT,
                body.clone(),
                &session,
                false
            )
            .await
            .status,
            403
        );
        assert!(downloads.list_after("owner", "", 1).is_empty());
        let accepted = handle(&downloads, &files, "POST", ROOT, body, &session, true).await;
        assert_eq!(
            accepted.status,
            200,
            "{}",
            String::from_utf8_lossy(&accepted.body)
        );
        let status: serde_json::Value = serde_json::from_slice(&accepted.body)?;
        let id = status["id"].as_str().unwrap();
        let source = format!("{ROOT}/{id}/source");
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                &source,
                br#"{"url":"https://example.org/new"}"#.to_vec(),
                &session,
                false
            )
            .await
            .status,
            403
        );
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                &source,
                br#"{"url":"https://example.org/new"}"#.to_vec(),
                &session,
                true
            )
            .await
            .status,
            200
        );
        Ok(())
    }

    #[derive(Default)]
    struct WebDavFixture {
        files: Mutex<BTreeMap<String, Bytes>>,
        changed_directory: AtomicBool,
        changed_publication: AtomicBool,
        publication_probes: AtomicUsize,
        lose_move_reply: AtomicBool,
        puts: AtomicUsize,
        moves: AtomicUsize,
    }

    async fn webdav(State(fixture): State<Arc<WebDavFixture>>, request: Request) -> Response {
        let (parts, body) = request.into_parts();
        let path = parts.uri.path();
        assert_eq!(
            parts.headers.get(header::AUTHORIZATION).unwrap(),
            "Basic dGVzdDpzZWNyZXQ="
        );
        match parts.method.as_str() {
            "PROPFIND" => {
                assert_eq!(parts.headers.get("depth").unwrap(), "0");
                let (kind, id, size) = if path == "/dav/target/" {
                    let id = if fixture.changed_directory.load(Ordering::SeqCst) {
                        "replaced"
                    } else {
                        "original"
                    };
                    ("<d:collection/>", id, 0)
                } else if let Some(bytes) = fixture.files.lock().unwrap().get(path) {
                    if path == "/dav/target/sample.zip" {
                        fixture.publication_probes.fetch_add(1, Ordering::SeqCst);
                    }
                    let id = if fixture.changed_publication.load(Ordering::SeqCst) {
                        "substituted-file"
                    } else {
                        "file-id"
                    };
                    ("", id, bytes.len())
                } else {
                    return StatusCode::NOT_FOUND.into_response();
                };
                (
                    StatusCode::MULTI_STATUS,
                    format!(r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>{path}</d:href><d:propstat>
                    <d:prop><d:resourcetype>{kind}</d:resourcetype><d:resource-id><d:href>urn:test:{id}</d:href></d:resource-id>
                    <d:getetag>"fixture-v1"</d:getetag><d:getcontentlength>{size}</d:getcontentlength></d:prop>
                    <d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response></d:multistatus>"#),
                ).into_response()
            }
            "PUT" => {
                assert_eq!(parts.headers.get(header::IF_NONE_MATCH).unwrap(), "*");
                let bytes = to_bytes(body, 1024).await.unwrap();
                let mut files = fixture.files.lock().unwrap();
                if files.contains_key(path) {
                    return StatusCode::PRECONDITION_FAILED.into_response();
                }
                fixture.puts.fetch_add(1, Ordering::SeqCst);
                files.insert(path.into(), bytes);
                StatusCode::CREATED.into_response()
            }
            "MOVE" => {
                assert_eq!(
                    parts.headers.get(header::IF_MATCH).unwrap(),
                    r#""fixture-v1""#
                );
                assert_eq!(parts.headers.get("overwrite").unwrap(), "F");
                let destination =
                    url::Url::parse(parts.headers.get("destination").unwrap().to_str().unwrap())
                        .unwrap();
                let mut files = fixture.files.lock().unwrap();
                if files.contains_key(destination.path()) {
                    return StatusCode::PRECONDITION_FAILED.into_response();
                }
                fixture.moves.fetch_add(1, Ordering::SeqCst);
                let bytes = files.remove(path).unwrap();
                files.insert(destination.path().into(), bytes);
                if fixture.lose_move_reply.swap(false, Ordering::SeqCst) {
                    StatusCode::INTERNAL_SERVER_ERROR.into_response()
                } else {
                    StatusCode::CREATED.into_response()
                }
            }
            "GET" => {
                assert_eq!(
                    parts.headers.get(header::IF_MATCH).unwrap(),
                    r#""fixture-v1""#
                );
                match fixture.files.lock().unwrap().get(path).cloned() {
                    Some(bytes) => Response::new(Body::from(bytes)),
                    None => StatusCode::NOT_FOUND.into_response(),
                }
            }
            _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
        }
    }

    async fn open_webdav(session: &Arc<Session>, root: &str) -> Result<String> {
        let reply = crate::storage::remote::handle(
            None, "POST", "/api/web-ui/platform/networks",
            serde_json::to_vec(&json!({
                "callbackId":"test", "config":{
                    "protocol":"WebDav","host":root,"username":"test","password":"secret","pathSeparator":"/"
                }
            }))?, session,
        ).await?;
        Ok(serde_json::from_slice::<Value>(&reply.body)?["id"]
            .as_str()
            .unwrap()
            .into())
    }

    async fn wait_progress(
        downloads: &DownloadStore,
        owner: &str,
        id: &str,
        matches: impl Fn(DownloadProgress) -> bool,
    ) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !matches(downloads.get(owner, id).unwrap().progress) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        Ok(())
    }

    #[cfg(feature = "pro")]
    mod cloud_downloads {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/pro/src/storage/remote/cloud/download_tests.rs"
        ));
    }

    #[tokio::test]
    async fn network_download_requires_same_authorized_directory_and_reconciles_a_lost_commit()
    -> Result<()> {
        use crate::runtime::access::{Access, Credentials};
        const PAYLOAD: &[u8] = b"download fixture bytes";
        let temp = tempfile::tempdir()?;
        let mut credentials = Credentials::load(temp.path())?;
        credentials.add("Download owner".into(), Access::Full)?;
        let owner = credentials.keys()[0].id.clone();
        let credentials = Arc::new(credentials);
        let fixture = Arc::new(WebDavFixture::default());
        fixture.lose_move_reply.store(true, Ordering::SeqCst);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let origin = format!("http://{}/dav/", listener.local_addr()?);
        let server_cancel = CancellationToken::new();
        let server = tokio::spawn({
            let cancel = server_cancel.clone();
            let app = Router::new().fallback(webdav).with_state(fixture.clone());
            async move {
                axum::serve(listener, app)
                    .with_graceful_shutdown(cancel.cancelled_owned())
                    .await
            }
        });
        let files = FilePolicy { private: vec![] };
        let session = Session::with_access(temp.path(), Access::Full, Some(owner.clone()))?;
        let handle_id = open_webdav(&session, &origin).await?;
        let downloads = Arc::new(DownloadStore::load(temp.path())?);
        let reply = handle(&downloads, &files, "POST", ROOT, serde_json::to_vec(&json!({
            "requestId":"network", "destinationHandle":handle_id, "startImmediately":true,
            "target":{"endpoint":{"kind":"network","id":"dav-test"},"directory":"/target","file_name":"sample.zip"},
            "source":{"url":"https://example.invalid/file?token=source-secret"}
        }))?, &session, true).await;
        assert_eq!(reply.status, 200, "{reply:?}");
        let response = serde_json::from_slice::<Value>(&reply.body)?;
        assert!(response.get("destinationHandle").is_none());
        let id = response["id"].as_str().unwrap();
        let source = downloads.begin_download(&owner, id)?;
        let stage = downloads.stage_directory(&owner, id)?.join("payload.bin");
        std::fs::write(&stage, PAYLOAD)?;
        session.close();
        downloads.finish_source(
            &owner,
            id,
            DownloadProgress::ReadyToDeliver {
                size: PAYLOAD.len() as u64,
                sha256: Sha256::digest(PAYLOAD).into(),
            },
        )?;
        drop(source);
        let cancel = CancellationToken::new();
        let worker = tokio::spawn({
            let downloads = downloads.clone();
            let credentials = credentials.clone();
            let cancel = cancel.clone();
            async move { downloads.run_remote_deliveries(&credentials, &cancel).await }
        });
        wait_progress(&downloads, &owner, id, |state| {
            matches!(state, DownloadProgress::NeedsDestination { .. })
        })
        .await?;
        assert!(fixture.files.lock().unwrap().is_empty());
        assert!(stage.exists());

        let resume = format!("{ROOT}/{id}/resume");
        let renew = Session::with_access(temp.path(), Access::Full, Some(owner.clone()))?;
        let status = handle(
            &downloads,
            &files,
            "POST",
            &resume,
            serde_json::to_vec(&json!({"destinationHandle":handle_id}))?,
            &renew,
            true,
        )
        .await;
        assert_eq!(status.status, 409, "{status:?}");
        let handle_id = open_webdav(&renew, &origin).await?;
        let binding = serde_json::to_vec(&json!({"destinationHandle":handle_id}))?;
        let unrelated =
            Session::with_access(temp.path(), Access::Full, Some("other-owner".into()))?;
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                &resume,
                binding.clone(),
                &unrelated,
                true
            )
            .await
            .status,
            404
        );
        let restricted = Session::with_access(
            temp.path(),
            Access::Scoped {
                features: BTreeSet::from([Feature::OutboundHttp]),
                directories: vec![],
            },
            Some(owner.clone()),
        )?;
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                &resume,
                binding.clone(),
                &restricted,
                true
            )
            .await
            .status,
            403
        );
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                &resume,
                binding.clone(),
                &renew,
                false
            )
            .await
            .status,
            403
        );
        fixture.changed_directory.store(true, Ordering::SeqCst);
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                &resume,
                binding.clone(),
                &renew,
                true
            )
            .await
            .status,
            409
        );
        fixture.changed_directory.store(false, Ordering::SeqCst);
        assert_eq!(
            handle(&downloads, &files, "POST", &resume, binding, &renew, true)
                .await
                .status,
            200
        );
        wait_progress(&downloads, &owner, id, |state| {
            matches!(state, DownloadProgress::NeedsVerification { .. })
        })
        .await?;
        assert_eq!(
            fixture
                .files
                .lock()
                .unwrap()
                .get("/dav/target/sample.zip")
                .unwrap(),
            PAYLOAD
        );
        cancel.cancel();
        worker.await?;
        renew.close();
        drop(downloads);

        let downloads = Arc::new(DownloadStore::load(temp.path())?);
        let session = Session::with_access(temp.path(), Access::Full, Some(owner.clone()))?;
        let handle_id = open_webdav(&session, &origin).await?;
        let cancel = CancellationToken::new();
        let worker = tokio::spawn({
            let downloads = downloads.clone();
            let cancel = cancel.clone();
            async move { downloads.run_remote_deliveries(&credentials, &cancel).await }
        });
        let probes = fixture.publication_probes.load(Ordering::SeqCst);
        fixture.changed_publication.store(true, Ordering::SeqCst);
        let binding = serde_json::to_vec(&json!({"destinationHandle":handle_id}))?;
        assert_eq!(
            handle(
                &downloads,
                &files,
                "POST",
                &resume,
                binding.clone(),
                &session,
                true
            )
            .await
            .status,
            200
        );
        tokio::time::timeout(Duration::from_secs(5), async {
            while fixture.publication_probes.load(Ordering::SeqCst) == probes {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        assert!(matches!(
            downloads.get(&owner, id).unwrap().progress,
            DownloadProgress::NeedsVerification { .. }
        ));
        assert!(stage.exists());
        fixture.changed_publication.store(false, Ordering::SeqCst);
        assert_eq!(
            handle(&downloads, &files, "POST", &resume, binding, &session, true)
                .await
                .status,
            200
        );
        wait_progress(&downloads, &owner, id, |state| {
            state == DownloadProgress::Completed
        })
        .await?;
        assert_eq!(fixture.puts.load(Ordering::SeqCst), 1);
        assert_eq!(fixture.moves.load(Ordering::SeqCst), 1);
        assert!(!stage.exists());
        cancel.cancel();
        worker.await?;
        server_cancel.cancel();
        server.await??;
        Ok(())
    }
}

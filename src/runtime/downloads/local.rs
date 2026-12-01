use super::{
    ConflictMode, DestinationIssue, DirectoryIdentity, DownloadEndpoint, DownloadProgress,
    DownloadStore, DownloadTask, FileIdentity, owned_task, sibling_names,
};
use crate::{
    runtime::{
        access::{Credentials, Feature},
        config::{random_id, restrict_private},
    },
    storage::files::{FilePolicy, file_identity, open_parent_nofollow, rename_no_replace},
};
use anyhow::{Context, Result, ensure};
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, OpenOptions};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_util::sync::CancellationToken;

pub(crate) fn directory_identity(directory: &Dir) -> Result<DirectoryIdentity> {
    let file = directory.try_clone()?.into_std_file();
    let identity = file_identity(&file).context("download directory identity unavailable")?;
    let created = file
        .metadata()?
        .created()
        .ok()
        .and_then(|created| created.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|elapsed| (elapsed.as_secs(), elapsed.subsec_nanos()));
    Ok(DirectoryIdentity {
        file: identity,
        created,
    })
}

enum Delivery {
    Completed,
    Blocked(DestinationIssue),
}

struct Publication<'a> {
    id: &'a str,
    size: u64,
    hash: [u8; 32],
}
impl Publication<'_> {
    fn from(progress: &DownloadProgress) -> Result<Publication<'_>> {
        match progress {
            DownloadProgress::Publishing {
                publication_id,
                size,
                sha256,
            } => Ok(Publication {
                id: publication_id,
                size: *size,
                hash: *sha256,
            }),
            _ => anyhow::bail!("download is not publishing"),
        }
    }
}

impl DownloadStore {
    pub(crate) fn authorize_local_destination(
        &self,
        owner: &str,
        id: &str,
        directory: DirectoryIdentity,
        file_name: Option<String>,
    ) -> Result<()> {
        self.update(owner, id, |task| {
            ensure!(
                task.target.endpoint == DownloadEndpoint::Local,
                "download destination is not local"
            );
            ensure!(
                task.local_directory.is_none_or(|saved| saved == directory),
                "download directory identity changed"
            );
            ensure!(
                task.destination_issue != Some(DestinationIssue::NameConflict)
                    || file_name.is_some(),
                "download name conflict requires a choice"
            );
            if let Some(name) = file_name {
                ensure!(
                    matches!(task.progress, DownloadProgress::NeedsDestination { .. }),
                    "download destination name is already bound"
                );
                task.local_name = Some(name);
                task.destination().validate()?;
                task.conflict_mode = ConflictMode::Ask;
            }
            match task.progress {
                DownloadProgress::NeedsDestination { size, sha256 } => {
                    task.progress = DownloadProgress::ReadyToDeliver { size, sha256 };
                }
                DownloadProgress::Publishing { .. }
                | DownloadProgress::Completed
                | DownloadProgress::Cancelled => {
                    anyhow::bail!("download destination cannot be changed");
                }
                _ => {}
            }
            task.local_directory = Some(directory);
            task.destination_issue = None;
            Ok(())
        })?;
        self.delivery_changed.notify_one();
        Ok(())
    }

    pub(crate) fn authorize_local_replacement(
        &self,
        owner: &str,
        id: &str,
        directory: DirectoryIdentity,
    ) -> Result<()> {
        self.update(owner, id, |task| {
            ensure!(
                task.target.endpoint == DownloadEndpoint::Local
                    && task.local_directory == Some(directory)
                    && task.destination_issue == Some(DestinationIssue::NameConflict),
                "download has no local name conflict"
            );
            let DownloadProgress::NeedsDestination { size, sha256 } = task.progress else {
                anyhow::bail!("download is not waiting for a destination");
            };
            task.conflict_mode = ConflictMode::Overwrite;
            task.progress = DownloadProgress::ReadyToDeliver { size, sha256 };
            task.destination_issue = None;
            Ok(())
        })?;
        self.delivery_changed.notify_one();
        Ok(())
    }

    pub(crate) async fn run_local_deliveries(
        self: Arc<Self>,
        data_dir: &Path,
        files: &Arc<FilePolicy>,
        cancel: &CancellationToken,
    ) {
        while !cancel.is_cancelled() {
            let pending = {
                let state = self.state.lock().expect("download state lock");
                state
                    .tasks
                    .values()
                    .filter(|task| {
                        task.target.endpoint == DownloadEndpoint::Local
                            && task.local_directory.is_some()
                            && !state.active_sources.contains_key(&task.id)
                            && (matches!(
                                task.progress,
                                DownloadProgress::ReadyToDeliver { .. }
                                    | DownloadProgress::NeedsVerification { .. }
                            ) || task.completed_stage.is_some())
                    })
                    .map(|task| (task.owner.clone(), task.id.clone()))
                    .collect::<Vec<_>>()
            };
            for (owner, id) in pending {
                if cancel.is_cancelled() {
                    return;
                }
                let store = self.clone();
                let data_dir = data_dir.to_path_buf();
                let files = files.clone();
                let cancel = cancel.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    if let Some(task) = store.get(&owner, &id)
                        && task.completed_stage.is_some()
                    {
                        return store.clean_published_stage(&data_dir, &files, &task);
                    }
                    store.deliver_local(&data_dir, &files, &owner, &id, &cancel)
                })
                .await;
            }
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = self.delivery_changed.notified() => {},
            }
        }
    }

    fn begin_local_delivery(&self, owner: &str, id: &str) -> Result<DownloadTask> {
        self.edit_state(|state| {
            ensure!(
                !state.active_sources.contains_key(id),
                "download source is still releasing the stage"
            );
            let task = owned_task(state, owner, id)?;
            ensure!(
                task.target.endpoint == DownloadEndpoint::Local && task.local_directory.is_some(),
                "download has no bound local directory"
            );
            let (publication_id, size, sha256) = match &task.progress {
                DownloadProgress::ReadyToDeliver { size, sha256 } => {
                    (random_id(16), *size, *sha256)
                }
                DownloadProgress::NeedsVerification {
                    publication_id,
                    size,
                    sha256,
                } => (publication_id.clone(), *size, *sha256),
                _ => anyhow::bail!("download is not ready for delivery"),
            };
            task.progress = DownloadProgress::Publishing {
                publication_id,
                size,
                sha256,
            };
            Ok(task.clone())
        })
    }

    fn deliver_local(
        &self,
        data_dir: &Path,
        files: &FilePolicy,
        owner: &str,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let mut task = self.begin_local_delivery(owner, id)?;
        let outcome = self.publish_local(data_dir, files, &mut task, cancel);
        let publication = Publication::from(&task.progress)?;
        let progress = match outcome {
            Ok(Delivery::Completed) => DownloadProgress::Completed,
            Ok(Delivery::Blocked(_)) => DownloadProgress::NeedsDestination {
                size: publication.size,
                sha256: publication.hash,
            },
            Err(_) if task.publication_file.is_some() => DownloadProgress::NeedsVerification {
                publication_id: publication.id.into(),
                size: publication.size,
                sha256: publication.hash,
            },
            Err(_) => DownloadProgress::NeedsDestination {
                size: publication.size,
                sha256: publication.hash,
            },
        };
        let issue = match &outcome {
            Ok(Delivery::Blocked(issue)) => Some(*issue),
            Err(_) if task.publication_file.is_none() => Some(DestinationIssue::Unavailable),
            _ => None,
        };
        let completed = progress == DownloadProgress::Completed;
        self.update(owner, id, |current| {
            ensure!(
                current.progress == task.progress,
                "download publication changed"
            );
            if completed {
                current.completed_stage = Some(publication.id.into());
            } else if !matches!(progress, DownloadProgress::NeedsVerification { .. }) {
                current.publication_file = None;
                current.replaced_file = None;
            }
            current.progress = progress;
            current.destination_issue = issue;
            Ok(())
        })?;
        if completed {
            let _ = self.remove_task_stage(id);
            if let Some(task) = self.get(owner, id) {
                let _ = self.clean_published_stage(data_dir, files, &task);
            }
        }
        outcome.map(|_| ())
    }

    fn clean_published_stage(
        &self,
        data_dir: &Path,
        files: &FilePolicy,
        task: &DownloadTask,
    ) -> Result<()> {
        let id = task
            .completed_stage
            .as_deref()
            .context("download publication stage not recorded")?;
        let target = task.destination();
        let (parent, _) = bound_parent(
            data_dir,
            files,
            task,
            &Path::new(&target.directory).join(&target.file_name),
        )?;
        let identity = task
            .publication_file
            .context("download publication identity not recorded")?;
        remove_owned(&parent, &temporary_name(id), identity)?;
        sync_directory(&parent)?;
        self.update(&task.owner, &task.id, |record| {
            record.completed_stage = None;
            record.publication_file = None;
            record.replaced_file = None;
            Ok(())
        })
    }

    fn publish_local(
        &self,
        data_dir: &Path,
        files: &FilePolicy,
        task: &mut DownloadTask,
        cancel: &CancellationToken,
    ) -> Result<Delivery> {
        let publication = Publication::from(&task.progress)?;
        let mut target = task.destination();
        let mut path = Path::new(&target.directory).join(&target.file_name);
        let (mut parent, mut name) = bound_parent(data_dir, files, task, &path)?;
        let temporary = temporary_name(publication.id);
        if task.publication_file.is_none()
            && task.conflict_mode == ConflictMode::KeepBoth
            && occupied(&parent, &name)?
        {
            let mut available = None;
            for candidate in sibling_names(&target.file_name) {
                if !occupied(&parent, Path::new(&candidate))? {
                    available = Some(candidate);
                    break;
                }
            }
            let Some(chosen) = available else {
                return Ok(Delivery::Blocked(DestinationIssue::NameConflict));
            };
            target.file_name = chosen;
            target.validate()?;
            path = Path::new(&target.directory).join(&target.file_name);
            (parent, name) = bound_parent(data_dir, files, task, &path)?;
            self.update(&task.owner, &task.id, |current| {
                ensure!(current.progress == task.progress);
                current.local_name = Some(target.file_name.clone());
                Ok(())
            })?;
            task.local_name = Some(target.file_name.clone());
        }

        let mut output = if let Some(identity) = task.publication_file {
            // The retained stage keeps the file identity live across a crash.
            if (task.replaced_file.is_some() || owned_file(&parent, &temporary, identity)?)
                && matches_final(&parent, &name, identity, &publication, cancel)?
            {
                sync_directory(&parent)?;
                return Ok(Delivery::Completed);
            }
            let output = open_regular(&parent, &temporary, true, false)?;
            ensure!(
                file_identity(&output) == Some(identity),
                "download staging ownership changed"
            );
            output
        } else {
            if occupied(&parent, &name)? {
                if task.conflict_mode != ConflictMode::Overwrite {
                    return Ok(Delivery::Blocked(DestinationIssue::NameConflict));
                }
                task.replaced_file = open_regular(&parent, &name, false, false)
                    .ok()
                    .and_then(|file| file_identity(&file));
                if task.replaced_file.is_none() {
                    return Ok(Delivery::Blocked(DestinationIssue::NameConflict));
                }
            }
            let output = open_regular(&parent, &temporary, true, true)?;
            let identity =
                file_identity(&output).context("download staging identity unavailable")?;
            let prepared = (|| {
                restrict_private(
                    Path::new(&target.directory).join(&temporary).as_path(),
                    false,
                )?;
                sync_directory(&parent)?;
                self.update(&task.owner, &task.id, |current| {
                    ensure!(
                        current.progress == task.progress,
                        "download publication changed"
                    );
                    current.publication_file = Some(identity);
                    current.replaced_file = task.replaced_file;
                    Ok(())
                })
            })();
            if let Err(error) = prepared {
                drop(output);
                let _ = remove_owned(&parent, &temporary, identity);
                return Err(error);
            }
            task.publication_file = Some(identity);
            output
        };

        let staged = self.task_stage(&task.id).join("payload.bin");
        let (source_dir, source_name, _) = open_parent_nofollow(&staged)?;
        let mut source = open_regular(&source_dir, &source_name, false, false)?;
        ensure!(
            source.metadata()?.len() == publication.size,
            "download payload size changed"
        );
        output.set_len(0)?;
        verify_bytes(&mut source, Some(&mut output), &publication, cancel)?;
        output.sync_all()?;

        let (parent, name) = bound_parent(data_dir, files, task, &path)?;
        let identity = task
            .publication_file
            .context("download staging identity missing")?;
        ensure!(
            owned_file(&parent, &temporary, identity)?,
            "download staging ownership changed"
        );
        ensure!(!cancel.is_cancelled(), "download publication interrupted");
        let published = if let Some(replaced) = task.replaced_file {
            if !owned_file(&parent, &name, replaced)? {
                drop(output);
                remove_owned(&parent, &temporary, identity)?;
                return Ok(Delivery::Blocked(DestinationIssue::NameConflict));
            }
            parent
                .rename(&temporary, &parent, &name)
                .map_err(anyhow::Error::from)
        } else {
            match parent.hard_link(&temporary, &parent, &name) {
                Err(error) if link_unavailable(&error) => {
                    rename_no_replace(&parent, &temporary, &parent, &name)
                }
                result => result.map_err(anyhow::Error::from),
            }
        };
        drop(output);
        if published.as_ref().is_err_and(|error| {
            error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == ErrorKind::AlreadyExists)
        }) && owned_file(&parent, &temporary, identity)?
            && !matches_final(&parent, &name, identity, &publication, cancel)?
        {
            remove_owned(&parent, &temporary, identity)?;
            return Ok(Delivery::Blocked(DestinationIssue::NameConflict));
        }
        published?;
        sync_directory(&parent)?;
        let (parent, name) = bound_parent(data_dir, files, task, &path)?;
        ensure!(
            matches_final(&parent, &name, identity, &publication, cancel)?,
            "download publication is unverified"
        );
        Ok(Delivery::Completed)
    }
}

fn temporary_name(id: &str) -> PathBuf {
    PathBuf::from(format!(".folderspan-download-{id}.part"))
}

fn link_unavailable(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::Unsupported | ErrorKind::PermissionDenied
    ) || (cfg!(windows) && matches!(error.raw_os_error(), Some(1 | 50)))
}

fn bound_parent(
    data_dir: &Path,
    files: &FilePolicy,
    task: &DownloadTask,
    path: &Path,
) -> Result<(Dir, PathBuf)> {
    let credentials = Credentials::load(data_dir)?;
    let key = credentials
        .keys()
        .iter()
        .find(|key| key.id == task.owner)
        .ok_or_else(|| std::io::Error::from(ErrorKind::PermissionDenied))?;
    key.access.require(Feature::OutboundHttp)?;
    let (parent, name) = files.download_parent(path, &key.access)?;
    ensure!(
        Some(directory_identity(&parent)?) == task.local_directory,
        "download destination directory changed"
    );
    Ok((parent, name))
}

fn open_regular(dir: &Dir, name: &Path, write: bool, create: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(write)
        .create_new(create)
        .follow(FollowSymlinks::No);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NONBLOCK);
    }
    let file = dir.open_with(name, &options)?.into_std();
    ensure!(
        file.metadata()?.is_file(),
        "download destination is not a regular file"
    );
    Ok(file)
}

fn occupied(dir: &Dir, name: &Path) -> Result<bool> {
    match dir.symlink_metadata(name) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn owned_file(dir: &Dir, name: &Path, identity: FileIdentity) -> Result<bool> {
    if !occupied(dir, name)? {
        return Ok(false);
    }
    Ok(open_regular(dir, name, false, false)
        .is_ok_and(|file| file_identity(&file) == Some(identity)))
}

fn remove_owned(dir: &Dir, name: &Path, identity: FileIdentity) -> Result<()> {
    if owned_file(dir, name, identity)? {
        dir.remove_file(name)?;
    }
    Ok(())
}

fn matches_final(
    dir: &Dir,
    name: &Path,
    identity: FileIdentity,
    publication: &Publication<'_>,
    cancel: &CancellationToken,
) -> Result<bool> {
    if !owned_file(dir, name, identity)? {
        return Ok(false);
    }
    let mut file = open_regular(dir, name, false, false)?;
    ensure!(
        file_identity(&file) == Some(identity),
        "download publication ownership changed"
    );
    verify_bytes(&mut file, None, publication, cancel)?;
    Ok(true)
}

fn verify_bytes(
    source: &mut File,
    mut output: Option<&mut File>,
    publication: &Publication<'_>,
    cancel: &CancellationToken,
) -> Result<()> {
    let mut bytes = zeroize::Zeroizing::new(vec![0; 64 * 1024]);
    let mut hash = Sha256::new();
    let mut remaining = publication.size;
    loop {
        ensure!(!cancel.is_cancelled(), "download publication interrupted");
        let read = source.read(&mut bytes)?;
        if read == 0 {
            break;
        }
        remaining = remaining
            .checked_sub(read as u64)
            .context("download payload size changed")?;
        hash.update(&bytes[..read]);
        if let Some(output) = output.as_mut() {
            output.write_all(&bytes[..read])?;
        }
    }
    ensure!(
        remaining == 0 && <[u8; 32]>::from(hash.finalize()) == publication.hash,
        "download payload verification failed"
    );
    Ok(())
}

fn sync_directory(directory: &Dir) -> Result<()> {
    #[cfg(unix)]
    directory.open(".")?.into_std().sync_all()?;
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        runtime::{
            access::{Access, DirectoryGrant},
            config::{Config, Settings, canonical_path},
            downloads::{DownloadSourceInput, DownloadTarget},
        },
        server::{self, App},
    };
    use std::{collections::BTreeSet, fs, time::Duration};

    const CONTENT: &[u8] = b"verified download";

    struct Fixture {
        _root: tempfile::TempDir,
        data: PathBuf,
        destination: PathBuf,
        files: Arc<FilePolicy>,
        owner: String,
    }

    impl Fixture {
        fn new() -> Result<Self> {
            let temp = tempfile::tempdir()?;
            let root = canonical_path(temp.path())?;
            let data = root.join("private");
            let destination = root.join("destination");
            fs::create_dir(&data)?;
            fs::create_dir(&destination)?;
            let mut credentials = Credentials::load(&data)?;
            credentials.add("Download owner".into(), grant(&destination, true))?;
            credentials.save(&data)?;
            let owner = credentials.keys()[0].id.clone();
            let files = Arc::new(FilePolicy {
                private: vec![data.clone()],
            });
            Ok(Self {
                _root: temp,
                data,
                destination,
                owner,
                files,
            })
        }

        fn parent(&self) -> Result<(Dir, PathBuf)> {
            self.files.download_parent(
                &self.destination.join("sample.zip"),
                &grant(&self.destination, true),
            )
        }

        fn stage(&self, store: &DownloadStore) -> Result<String> {
            self.stage_with_mode(store, ConflictMode::Ask)
        }

        fn stage_with_mode(
            &self,
            store: &DownloadStore,
            conflict_mode: ConflictMode,
        ) -> Result<String> {
            let (directory, _) = self.parent()?;
            let task = store.admit_destination_source(
                &self.owner,
                "request",
                DownloadTarget {
                    endpoint: DownloadEndpoint::Local,
                    directory: self.destination.to_str().unwrap().into(),
                    file_name: "sample.zip".into(),
                },
                true,
                DownloadSourceInput {
                    url: "https://example.org/download".to_owned().into(),
                    authorization: "".to_owned().into(),
                    cookie: "".to_owned().into(),
                    user_agent: "".to_owned().into(),
                    connections: crate::downloads::DEFAULT_DOWNLOAD_CONNECTIONS,
                    headers: Default::default(),
                },
                (Some(directory_identity(&directory)?), None, conflict_mode),
            )?;
            let attempt = store.begin_download(&self.owner, &task.id)?;
            fs::write(
                store
                    .stage_directory(&self.owner, &task.id)?
                    .join("payload.bin"),
                CONTENT,
            )?;
            store.finish_source(
                &self.owner,
                &task.id,
                DownloadProgress::ReadyToDeliver {
                    size: CONTENT.len() as u64,
                    sha256: Sha256::digest(CONTENT).into(),
                },
            )?;
            drop(attempt);
            Ok(task.id)
        }

        fn change_grant(&self, write: bool) -> Result<()> {
            let mut keys = Credentials::load(&self.data)?;
            keys.edit(
                &self.owner,
                "Download owner".into(),
                grant(&self.destination, write),
            )?;
            keys.save(&self.data)
        }
    }

    fn grant(path: &Path, write: bool) -> Access {
        Access::Scoped {
            features: BTreeSet::from([Feature::OutboundHttp]),
            directories: vec![DirectoryGrant {
                path: path.into(),
                write,
            }],
        }
    }

    #[tokio::test]
    async fn local_download_is_delivered_by_the_restarted_host_without_a_session() -> Result<()> {
        let fixture = Fixture::new()?;
        let store = DownloadStore::load(&fixture.data)?;
        let id = fixture.stage(&store)?;
        drop(store);
        let host = App::new(
            Config {
                data_dir: fixture.data.clone(),
                settings: Settings {
                    web_root: fixture.data.clone(),
                    bind_address: None,
                    port: 0,
                    allowed_origins: String::new(),
                },
            },
            Credentials::load(&fixture.data)?,
        )?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let cancel = CancellationToken::new();
        let server = tokio::spawn(server::serve(listener, host.clone(), cancel.clone()));
        let completed = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let done = host.downloads.get(&fixture.owner, &id).is_some_and(|task| {
                    task.progress == DownloadProgress::Completed && task.completed_stage.is_none()
                });
                if done {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        cancel.cancel();
        server.await??;
        completed?;
        assert_eq!(fs::read(fixture.destination.join("sample.zip"))?, CONTENT);
        assert!(!host.downloads.task_stage(&id).exists());
        assert_eq!(fs::read_dir(&fixture.destination)?.count(), 1);
        Ok(())
    }

    #[test]
    fn local_download_does_not_publish_to_replaced_or_read_only_directories() -> Result<()> {
        let fixture = Fixture::new()?;
        let store = DownloadStore::load(&fixture.data)?;
        let id = fixture.stage(&store)?;
        let moved = fixture.destination.with_extension("moved");
        fs::rename(&fixture.destination, &moved)?;
        fs::create_dir(&fixture.destination)?;

        let cancel = CancellationToken::new();
        assert!(
            store
                .deliver_local(&fixture.data, &fixture.files, &fixture.owner, &id, &cancel)
                .is_err()
        );
        assert!(!fixture.destination.join("sample.zip").exists());
        let (replacement, _) = fixture.parent()?;
        assert!(
            store
                .authorize_local_destination(
                    &fixture.owner,
                    &id,
                    directory_identity(&replacement)?,
                    None
                )
                .is_err()
        );
        fs::remove_dir(&fixture.destination)?;
        fs::rename(&moved, &fixture.destination)?;

        let (original, _) = fixture.parent()?;
        let identity = directory_identity(&original)?;
        fixture.change_grant(false)?;
        store.authorize_local_destination(&fixture.owner, &id, identity, None)?;
        assert!(
            store
                .deliver_local(&fixture.data, &fixture.files, &fixture.owner, &id, &cancel)
                .is_err()
        );
        assert!(!fixture.destination.join("sample.zip").exists());
        assert!(store.task_stage(&id).join("payload.bin").is_file());
        fixture.change_grant(true)?;
        store.authorize_local_destination(&fixture.owner, &id, identity, None)?;
        store.deliver_local(&fixture.data, &fixture.files, &fixture.owner, &id, &cancel)?;
        assert_eq!(fs::read(fixture.destination.join("sample.zip"))?, CONTENT);
        Ok(())
    }

    #[test]
    fn local_download_preserves_existing_file_and_reuses_payload_after_rename() -> Result<()> {
        let fixture = Fixture::new()?;
        let store = DownloadStore::load(&fixture.data)?;
        let id = fixture.stage(&store)?;
        let original = fixture.destination.join("sample.zip");
        fs::write(&original, b"user file")?;
        let cancel = CancellationToken::new();
        store.deliver_local(&fixture.data, &fixture.files, &fixture.owner, &id, &cancel)?;
        let blocked = store.get(&fixture.owner, &id).unwrap();
        assert_eq!(
            blocked.destination_issue,
            Some(DestinationIssue::NameConflict)
        );
        assert_eq!(fs::read(&original)?, b"user file");
        let (parent, _) = fixture.parent()?;
        store.authorize_local_destination(
            &fixture.owner,
            &id,
            directory_identity(&parent)?,
            Some("sample (2).zip".into()),
        )?;
        store.deliver_local(&fixture.data, &fixture.files, &fixture.owner, &id, &cancel)?;
        assert_eq!(fs::read(&original)?, b"user file");
        assert_eq!(
            fs::read(fixture.destination.join("sample (2).zip"))?,
            CONTENT
        );
        Ok(())
    }

    #[test]
    fn local_download_applies_the_saved_mode_after_restart() -> Result<()> {
        for mode in [ConflictMode::KeepBoth, ConflictMode::Overwrite] {
            let fixture = Fixture::new()?;
            let store = DownloadStore::load(&fixture.data)?;
            let id = fixture.stage_with_mode(&store, mode)?;
            let original = fixture.destination.join("sample.zip");
            fs::write(&original, b"user file")?;
            drop(store);

            let store = DownloadStore::load(&fixture.data)?;
            store.deliver_local(
                &fixture.data,
                &fixture.files,
                &fixture.owner,
                &id,
                &CancellationToken::new(),
            )?;
            let task = store.get(&fixture.owner, &id).unwrap();
            assert_eq!(task.progress, DownloadProgress::Completed);
            if mode == ConflictMode::KeepBoth {
                assert_eq!(fs::read(&original)?, b"user file");
                assert_eq!(task.destination().file_name, "sample (2).zip");
            } else {
                assert_eq!(task.destination().file_name, "sample.zip");
                assert!(!fixture.destination.join("sample (2).zip").exists());
            }
            assert_eq!(
                fs::read(fixture.destination.join(task.destination().file_name))?,
                CONTENT
            );
        }
        Ok(())
    }

    #[test]
    fn local_download_can_explicitly_resolve_a_conflict_by_replacing_the_file() -> Result<()> {
        let fixture = Fixture::new()?;
        let store = DownloadStore::load(&fixture.data)?;
        let id = fixture.stage(&store)?;
        let original = fixture.destination.join("sample.zip");
        fs::write(&original, b"user file")?;
        let cancel = CancellationToken::new();
        store.deliver_local(&fixture.data, &fixture.files, &fixture.owner, &id, &cancel)?;
        assert_eq!(fs::read(&original)?, b"user file");
        let (parent, _) = fixture.parent()?;
        let identity = directory_identity(&parent)?;
        assert!(
            store
                .authorize_local_destination(&fixture.owner, &id, identity, None)
                .is_err()
        );
        store.authorize_local_replacement(&fixture.owner, &id, identity)?;
        store.deliver_local(&fixture.data, &fixture.files, &fixture.owner, &id, &cancel)?;
        assert_eq!(fs::read(&original)?, CONTENT);
        assert_eq!(
            store.get(&fixture.owner, &id).unwrap().progress,
            DownloadProgress::Completed
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn local_download_treats_a_symlink_at_the_destination_as_a_collision() -> Result<()> {
        let fixture = Fixture::new()?;
        let store = DownloadStore::load(&fixture.data)?;
        let id = fixture.stage(&store)?;
        let original = fixture.destination.join("sample.zip");
        let protected = fixture.destination.with_extension("other");
        fs::write(&protected, b"separate file")?;
        std::os::unix::fs::symlink(&protected, &original)?;

        store.deliver_local(
            &fixture.data,
            &fixture.files,
            &fixture.owner,
            &id,
            &CancellationToken::new(),
        )?;
        let blocked = store.get(&fixture.owner, &id).unwrap();
        assert_eq!(
            blocked.destination_issue,
            Some(DestinationIssue::NameConflict)
        );
        let (parent, _) = fixture.parent()?;
        store.authorize_local_replacement(&fixture.owner, &id, directory_identity(&parent)?)?;
        store.deliver_local(
            &fixture.data,
            &fixture.files,
            &fixture.owner,
            &id,
            &CancellationToken::new(),
        )?;
        assert_eq!(
            store.get(&fixture.owner, &id).unwrap().destination_issue,
            Some(DestinationIssue::NameConflict)
        );
        assert_eq!(fs::read_link(&original)?, protected);
        assert_eq!(fs::read(protected)?, b"separate file");
        Ok(())
    }

    #[test]
    fn local_download_verifies_lost_commit_with_the_retained_stage_identity() -> Result<()> {
        for replace in [false, true] {
            let fixture = Fixture::new()?;
            let store = DownloadStore::load(&fixture.data)?;
            let id = fixture.stage(&store)?;
            let task = store.begin_local_delivery(&fixture.owner, &id)?;
            let publication = Publication::from(&task.progress)?;
            let temporary = temporary_name(publication.id);
            let (parent, name) = fixture.parent()?;
            let mut file = open_regular(&parent, &temporary, true, true)?;
            file.write_all(CONTENT)?;
            file.sync_all()?;
            let file_id = file_identity(&file);
            store.update(&fixture.owner, &id, |current| {
                current.publication_file = file_id;
                Ok(())
            })?;
            drop(file);
            parent.hard_link(&temporary, &parent, &name)?;
            if replace {
                // Holding the original stage prevents even inode reuse for a same-content replacement.
                parent.remove_file(&name)?;
                fs::write(fixture.destination.join(&name), CONTENT)?;
            }
            drop(store);

            let restored = DownloadStore::load(&fixture.data)?;
            assert!(matches!(
                restored.get(&fixture.owner, &id).unwrap().progress,
                DownloadProgress::NeedsVerification { .. }
            ));
            restored.deliver_local(
                &fixture.data,
                &fixture.files,
                &fixture.owner,
                &id,
                &CancellationToken::new(),
            )?;
            let settled = restored.get(&fixture.owner, &id).unwrap();
            if replace {
                assert_eq!(
                    settled.destination_issue,
                    Some(DestinationIssue::NameConflict)
                );
                assert!(restored.task_stage(&id).join("payload.bin").exists());
            } else {
                assert_eq!(settled.progress, DownloadProgress::Completed);
                assert!(!restored.task_stage(&id).exists());
            }
            assert_eq!(fs::read(fixture.destination.join(&name))?, CONTENT);
            assert!(!fixture.destination.join(temporary).exists());
        }
        Ok(())
    }
}

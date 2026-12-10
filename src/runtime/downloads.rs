mod local;
mod remote;
pub(crate) use remote::RemoteDestination;
mod source_secrets;

pub(crate) use local::directory_identity;

pub use source_secrets::DownloadSourceInput;
pub(crate) use source_secrets::{DEFAULT_DOWNLOAD_CONNECTIONS, MAX_DOWNLOAD_CONNECTIONS};

use super::config::{private_directory, random_id, read_state, write_private};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

use tokio_util::sync::CancellationToken;

const VERSION: u32 = 1;
const STATE_LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Debug)]
pub(crate) struct AdmissionConflict;
impl std::fmt::Display for AdmissionConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("conflicting download admission")
    }
}
impl std::error::Error for AdmissionConflict {}

enum AdmissionSource {
    Digest([u8; 32]),
    Protected(DownloadSourceInput),
}

pub(crate) fn sibling_names(original: &str) -> impl Iterator<Item = String> + '_ {
    let path = Path::new(original);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("download");
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty());
    let suffix = extension.map(|ext| format!(".{ext}")).unwrap_or_default();
    (2..=100).map(move |number| {
        let mut name = format!("{stem} ({number}){suffix}");
        if name.len() > 255 {
            name = format!("download ({number})");
        }
        name
    })
}

pub(crate) fn is_download_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DownloadEndpoint {
    Local,
    Device {
        id: String,
    },
    Network {
        id: String,
        #[serde(
            default,
            rename = "directoryId",
            skip_serializing_if = "Option::is_none"
        )]
        directory_id: Option<String>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadTarget {
    pub endpoint: DownloadEndpoint,
    pub directory: String,
    pub file_name: String,
}

pub(crate) fn validate_download_filename(name: &str) -> Result<()> {
    ensure!(
        crate::storage::remote::safe_segment(name)
            && name.len() <= 255
            && !name.contains([':', '*', '?', '"', '<', '>', '|'])
            && !name.chars().any(char::is_control)
            && !name.ends_with(['.', ' ']),
        "invalid download filename"
    );
    Ok(())
}

impl DownloadTarget {
    pub(crate) fn validate(&self) -> Result<()> {
        validate_download_filename(&self.file_name)?;
        ensure!(
            !self.directory.is_empty()
                && self.directory.len() <= 4096
                && !self.directory.chars().any(char::is_control)
                && !Path::new(&self.directory)
                    .components()
                    .any(|c| c == Component::ParentDir),
            "invalid download directory"
        );
        match &self.endpoint {
            DownloadEndpoint::Local => ensure!(
                Path::new(&self.directory).is_absolute(),
                "absolute directory required"
            ),
            DownloadEndpoint::Device { id } | DownloadEndpoint::Network { id, .. } => {
                ensure!(
                    !id.is_empty() && !id.chars().any(char::is_control),
                    "invalid target identity"
                );
                crate::storage::remote::validate_write_path(&self.directory)?;
            }
        }
        if let DownloadEndpoint::Network {
            directory_id: Some(id),
            ..
        } = &self.endpoint
        {
            ensure!(
                !id.is_empty()
                    && id.encode_utf16().count() <= 4096
                    && !id.chars().any(char::is_control),
                "invalid download directory identity"
            );
        }
        if matches!(self.endpoint, DownloadEndpoint::Network { .. }) {
            ensure!(
                self.directory.trim() == self.directory
                    && !self.directory.contains('\\')
                    && !self
                        .directory
                        .split('/')
                        .chain(std::iter::once(self.file_name.as_str()))
                        .any(|name| name.eq_ignore_ascii_case(".folderspan-vault")),
                "invalid download network directory"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmedRange {
    pub first: u64,
    pub last: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadCheckpoint {
    pub resource_sha256: [u8; 32],
    pub validator_sha256: [u8; 32],
    pub length: u64,
    pub ranges: Vec<ConfirmedRange>,
}

impl DownloadCheckpoint {
    fn validate(&self) -> Result<()> {
        let mut next = 0;
        for part in &self.ranges {
            ensure!(
                part.first >= next && part.first <= part.last && part.last < self.length,
                "invalid or overlapping download checkpoint ranges"
            );
            next = part.last + 1;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum DownloadProgress {
    WaitingToStart,
    Queued,
    Downloading,
    Paused,
    NeedsSource,
    NeedsRestart,
    ReadyToDeliver {
        size: u64,
        sha256: [u8; 32],
    },
    NeedsDestination {
        size: u64,
        sha256: [u8; 32],
    },
    Publishing {
        publication_id: String,
        size: u64,
        sha256: [u8; 32],
    },
    NeedsVerification {
        publication_id: String,
        size: u64,
        sha256: [u8; 32],
    },
    Completed,
    Cancelled,
}

type FileIdentity = (u64, u64);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct DirectoryIdentity {
    file: FileIdentity,
    created: Option<(u64, u32)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DestinationIssue {
    NameConflict,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ConflictMode {
    #[default]
    Ask,
    KeepBoth,
    Overwrite,
}

impl ConflictMode {
    fn is_ask(&self) -> bool {
        *self == Self::Ask
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadTask {
    pub id: String,
    owner: String,
    admission: String,
    admission_digest: [u8; 32],
    pub target: DownloadTarget,
    pub progress: DownloadProgress,
    pub checkpoint: Option<DownloadCheckpoint>,
    #[serde(default, skip_serializing_if = "ConflictMode::is_ask")]
    conflict_mode: ConflictMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaced_file: Option<FileIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_directory: Option<DirectoryIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    local_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    publication_file: Option<FileIdentity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    completed_stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) destination_issue: Option<DestinationIssue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote_directory: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote_publication: Option<remote::RemotePublication>,
}

impl DownloadTask {
    pub(crate) fn destination(&self) -> DownloadTarget {
        let mut target = self.target.clone();
        if let Some(name) = &self.local_name {
            target.file_name.clone_from(name);
        }
        target
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct State {
    version: u32,
    tasks: BTreeMap<String, DownloadTask>,
    #[serde(skip)]
    active_sources: BTreeMap<String, CancellationToken>,
}

pub struct DownloadStore {
    path: PathBuf,
    state: Mutex<State>,
    pub(crate) source_queue_changed: tokio::sync::Notify,
    delivery_changed: tokio::sync::Notify,
    network_deliveries: Mutex<BTreeMap<String, remote::Binding>>,
    network_delivery_changed: tokio::sync::Notify,
}

pub struct DownloadSourceAttempt<'a> {
    store: &'a DownloadStore,
    pub(crate) owner: String,
    pub(crate) id: String,
    pub(crate) cancel: CancellationToken,
}

impl Drop for DownloadSourceAttempt<'_> {
    fn drop(&mut self) {
        let progress = {
            let mut state = self.store.state.lock().expect("download state lock");
            state.active_sources.remove(&self.id);
            state.tasks.get(&self.id).map(|task| task.progress.clone())
        };
        match progress {
            Some(DownloadProgress::Cancelled) => {
                let _ = self.store.remove_task_stage(&self.id);
            }
            Some(DownloadProgress::ReadyToDeliver { .. }) => {
                self.store.delivery_changed.notify_one();
                self.store.network_delivery_changed.notify_one();
            }
            _ => {}
        }
    }
}

impl DownloadStore {
    pub fn load(data_dir: &Path) -> Result<Self> {
        let directory = data_dir.join("downloads");
        private_directory(&directory)?;
        let path = directory.join("tasks.json");
        let mut state = match read_state(&path, STATE_LIMIT)? {
            Some(bytes) => serde_json::from_slice::<State>(&bytes)?,
            None => State {
                version: VERSION,
                tasks: BTreeMap::new(),
                active_sources: BTreeMap::new(),
            },
        };
        ensure!(
            state.version == VERSION,
            "unsupported download state version"
        );
        let mut admissions = BTreeSet::new();
        let mut changed = false;
        for (id, task) in &mut state.tasks {
            ensure!(
                is_download_id(id)
                    && id == &task.id
                    && admissions.insert((task.owner.clone(), task.admission.clone())),
                "invalid download task identity"
            );
            task.target.validate()?;
            task.destination().validate()?;
            if let Some(receipt) = &task.remote_publication {
                ensure!(
                    !matches!(task.target.endpoint, DownloadEndpoint::Local)
                        && task.remote_directory.is_some()
                        && is_download_id(&receipt.id),
                    "invalid remote publication identity"
                );
            }
            if let DownloadProgress::Publishing { publication_id, .. }
            | DownloadProgress::NeedsVerification { publication_id, .. } = &task.progress
            {
                ensure!(
                    is_download_id(publication_id),
                    "invalid publication identity"
                );
            }
            if let Some(stage) = &task.completed_stage {
                ensure!(
                    task.progress == DownloadProgress::Completed && is_download_id(stage),
                    "invalid completed publication identity"
                );
            }
            if let Some(checkpoint) = &task.checkpoint {
                checkpoint.validate()?;
            }
            let recovered = match &task.progress {
                DownloadProgress::Downloading => Some(DownloadProgress::Queued),
                DownloadProgress::Publishing { size, sha256, .. }
                    if task
                        .remote_publication
                        .as_ref()
                        .is_some_and(|receipt| !receipt.commit_started) =>
                {
                    task.destination_issue = Some(DestinationIssue::Unavailable);
                    Some(DownloadProgress::NeedsDestination {
                        size: *size,
                        sha256: *sha256,
                    })
                }
                DownloadProgress::Publishing {
                    publication_id,
                    size,
                    sha256,
                } => Some(DownloadProgress::NeedsVerification {
                    publication_id: publication_id.clone(),
                    size: *size,
                    sha256: *sha256,
                }),
                _ => None,
            };
            if let Some(progress) = recovered {
                task.progress = progress;
                changed = true;
            }
        }
        if changed {
            Self::write(&path, &state)?;
        }
        let cleanup = state
            .tasks
            .values()
            .filter_map(|task| {
                clears_download_source(&task.progress).then_some((
                    task.id.clone(),
                    matches!(
                        task.progress,
                        DownloadProgress::Cancelled | DownloadProgress::Completed
                    ),
                ))
            })
            .collect::<Vec<_>>();
        let store = Self {
            path,
            state: Mutex::new(state),
            source_queue_changed: tokio::sync::Notify::new(),
            delivery_changed: tokio::sync::Notify::new(),
            network_deliveries: Mutex::new(BTreeMap::new()),
            network_delivery_changed: tokio::sync::Notify::new(),
        };
        for (id, terminal) in cleanup {
            if terminal {
                store.remove_task_stage(&id)?;
            } else {
                store.delete_source(&id)?;
            }
        }
        store.clear_uncommitted_sources(&directory)?;
        Ok(store)
    }

    pub fn admit(
        &self,
        owner: &str,
        admission: &str,
        admission_digest: [u8; 32],
        target: DownloadTarget,
        start_immediately: bool,
    ) -> Result<DownloadTask> {
        self.admit_inner(
            owner,
            admission,
            target,
            start_immediately,
            AdmissionSource::Digest(admission_digest),
            (None, None, ConflictMode::Ask),
        )
    }

    pub fn admit_with_source(
        &self,
        owner: &str,
        admission: &str,
        target: DownloadTarget,
        start_immediately: bool,
        input: DownloadSourceInput,
    ) -> Result<DownloadTask> {
        self.admit_bound_source(owner, admission, target, start_immediately, input, None)
    }

    pub(crate) fn admit_bound_source(
        &self,
        owner: &str,
        admission: &str,
        target: DownloadTarget,
        start_immediately: bool,
        input: DownloadSourceInput,
        local_directory: Option<DirectoryIdentity>,
    ) -> Result<DownloadTask> {
        self.admit_destination_source(
            owner,
            admission,
            target,
            start_immediately,
            input,
            (local_directory, None, ConflictMode::Ask),
        )
    }

    pub(crate) fn admit_destination_source(
        &self,
        owner: &str,
        admission: &str,
        target: DownloadTarget,
        start_immediately: bool,
        input: DownloadSourceInput,
        destination: (Option<DirectoryIdentity>, Option<String>, ConflictMode),
    ) -> Result<DownloadTask> {
        input.request()?;
        self.admit_inner(
            owner,
            admission,
            target,
            start_immediately,
            AdmissionSource::Protected(input),
            destination,
        )
    }

    fn admit_inner(
        &self,
        owner: &str,
        admission: &str,
        target: DownloadTarget,
        start_immediately: bool,
        source: AdmissionSource,
        destination: (Option<DirectoryIdentity>, Option<String>, ConflictMode),
    ) -> Result<DownloadTask> {
        let (local_directory, remote_directory, conflict_mode) = destination;
        ensure!(
            conflict_mode != ConflictMode::Overwrite || target.endpoint == DownloadEndpoint::Local,
            "download destination does not support replacement"
        );
        ensure!(
            !owner.is_empty() && !admission.is_empty() && admission.len() <= 128,
            "invalid download admission"
        );
        target.validate()?;
        let mut current = self.state.lock().expect("download state lock");
        let (admission_digest, protected) = match source {
            AdmissionSource::Digest(digest) => (digest, None),
            AdmissionSource::Protected(input) => {
                let cipher = self.source_cipher(true)?;
                let request = zeroize::Zeroizing::new(if conflict_mode == ConflictMode::Ask {
                    serde_json::to_vec(&(start_immediately, &input))?
                } else {
                    serde_json::to_vec(&(start_immediately, &input, conflict_mode))?
                });
                let digest =
                    cipher.authentication_tag(b"folderspan-download-admission-v1", &request);
                (digest, Some((cipher, input)))
            }
        };
        if let Some(old) = current
            .tasks
            .values()
            .find(|task| task.owner == owner && task.admission == admission)
        {
            ensure!(
                old.admission_digest == admission_digest
                    && old.target == target
                    && (local_directory.is_none() || old.local_directory == local_directory)
                    && (remote_directory.is_none() || old.remote_directory == remote_directory),
                AdmissionConflict
            );
            return Ok(old.clone());
        }
        let task = DownloadTask {
            id: random_id(16),
            owner: owner.into(),
            admission: admission.into(),
            admission_digest,
            target,
            progress: if start_immediately {
                DownloadProgress::Queued
            } else {
                DownloadProgress::WaitingToStart
            },
            checkpoint: None,
            conflict_mode,
            replaced_file: None,
            local_directory,
            local_name: None,
            publication_file: None,
            completed_stage: None,
            destination_issue: None,
            remote_directory,
            remote_publication: None,
        };
        let mut next = current.clone();
        next.tasks.insert(task.id.clone(), task.clone());
        if let Some((cipher, input)) = protected {
            self.write_source(&task, input, &cipher)?;
        }
        if let Err(error) = Self::write(&self.path, &next) {
            let _ = self.delete_source(&task.id);
            return Err(error);
        }
        *current = next;
        self.source_queue_changed.notify_one();
        Ok(task)
    }

    fn clear_uncommitted_sources(&self, directory: &Path) -> Result<()> {
        let state = self.state.lock().expect("download state lock");
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(id) = name.to_str().filter(|name| is_download_id(name)) else {
                continue;
            };
            if entry.file_type()?.is_dir() && !state.tasks.contains_key(id) {
                self.delete_source(id)?;
                let _ = std::fs::remove_dir(entry.path());
            }
        }
        Ok(())
    }

    pub(crate) fn queued_sources(&self) -> Vec<(String, String)> {
        self.state
            .lock()
            .expect("download state lock")
            .tasks
            .values()
            .filter(|task| task.progress == DownloadProgress::Queued)
            .map(|task| (task.owner.clone(), task.id.clone()))
            .collect()
    }

    pub fn get(&self, owner: &str, id: &str) -> Option<DownloadTask> {
        self.state
            .lock()
            .expect("download state lock")
            .tasks
            .get(id)
            .filter(|task| task.owner == owner)
            .cloned()
    }

    pub(crate) fn list_after(&self, owner: &str, after: &str, limit: usize) -> Vec<DownloadTask> {
        self.state
            .lock()
            .expect("download state lock")
            .tasks
            .range::<str, _>((std::ops::Bound::Excluded(after), std::ops::Bound::Unbounded))
            .map(|(_, task)| task)
            .filter(|task| task.owner == owner)
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn queue_download(&self, owner: &str, id: &str) -> Result<()> {
        self.update(owner, id, |task| {
            ensure!(
                matches!(
                    task.progress,
                    DownloadProgress::WaitingToStart
                        | DownloadProgress::Paused
                        | DownloadProgress::NeedsSource
                        | DownloadProgress::NeedsRestart
                ),
                "download is not ready to queue"
            );
            task.progress = DownloadProgress::Queued;
            Ok(())
        })?;
        self.source_queue_changed.notify_one();
        Ok(())
    }

    pub fn restart_download(&self, owner: &str, id: &str) -> Result<()> {
        self.update(owner, id, |task| {
            ensure!(
                task.progress == DownloadProgress::NeedsRestart,
                "download does not require a restart"
            );
            task.checkpoint = None;
            task.progress = DownloadProgress::Queued;
            Ok(())
        })?;
        self.source_queue_changed.notify_one();
        Ok(())
    }

    pub fn begin_download(&self, owner: &str, id: &str) -> Result<DownloadSourceAttempt<'_>> {
        let cancel = CancellationToken::new();
        self.edit_state(|next| {
            let stopped = !next.active_sources.contains_key(id);
            let task = owned_task(next, owner, id)?;
            ensure!(stopped, "download source is still stopping");
            ensure!(
                task.progress == DownloadProgress::Queued,
                "download is not queued"
            );
            task.progress = DownloadProgress::Downloading;
            next.active_sources.insert(id.into(), cancel.clone());
            Ok(())
        })?;
        Ok(DownloadSourceAttempt {
            store: self,
            owner: owner.into(),
            id: id.into(),
            cancel,
        })
    }

    pub fn pause_download(&self, owner: &str, id: &str) -> Result<()> {
        let cancel = self.edit_state(|next| {
            let task = owned_task(next, owner, id)?;
            ensure!(
                matches!(
                    task.progress,
                    DownloadProgress::Queued
                        | DownloadProgress::Downloading
                        | DownloadProgress::Paused
                ),
                "download is not pausable"
            );
            task.progress = DownloadProgress::Paused;
            Ok(next.active_sources.get(id).cloned())
        })?;
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
        Ok(())
    }

    pub fn cancel_download(&self, owner: &str, id: &str) -> Result<()> {
        let cancel = self.edit_state(|next| {
            let task = owned_task(next, owner, id)?;
            ensure!(
                !matches!(
                    task.progress,
                    DownloadProgress::Publishing { .. }
                        | DownloadProgress::NeedsVerification { .. }
                        | DownloadProgress::Completed
                ),
                "the download destination must be verified before cancellation"
            );
            task.progress = DownloadProgress::Cancelled;
            task.checkpoint = None;
            Ok(next.active_sources.get(id).cloned())
        })?;
        if let Some(cancel) = cancel {
            cancel.cancel();
        } else {
            self.remove_task_stage(id)?;
        }
        Ok(())
    }

    fn task_stage(&self, id: &str) -> PathBuf {
        self.path.parent().expect("download state parent").join(id)
    }

    fn remove_task_stage(&self, id: &str) -> Result<()> {
        match std::fs::remove_dir_all(self.task_stage(id)) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    pub(crate) fn existing_stage(&self, owner: &str, id: &str) -> Option<PathBuf> {
        self.get(owner, id)?;
        let stage = self.task_stage(id);
        std::fs::symlink_metadata(&stage)
            .is_ok_and(|metadata| metadata.is_dir())
            .then_some(stage)
    }

    pub fn save_checkpoint(
        &self,
        owner: &str,
        id: &str,
        checkpoint: DownloadCheckpoint,
    ) -> Result<()> {
        checkpoint.validate()?;
        self.update(owner, id, |task| {
            ensure!(
                task.progress == DownloadProgress::Downloading,
                "download is not running"
            );
            ensure!(
                task.checkpoint.as_ref().is_none_or(|old| {
                    old.resource_sha256 == checkpoint.resource_sha256
                        && old.validator_sha256 == checkpoint.validator_sha256
                        && old.length == checkpoint.length
                }),
                "download representation changed"
            );
            task.checkpoint = Some(checkpoint);
            Ok(())
        })
    }

    pub(crate) fn stage_directory(&self, owner: &str, id: &str) -> Result<PathBuf> {
        let task = self
            .get(owner, id)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        ensure!(
            task.progress == DownloadProgress::Downloading,
            "download is not running"
        );
        let root = self.task_stage(&task.id);
        private_directory(&root)?;
        Ok(root)
    }

    pub(crate) fn finish_source(
        &self,
        owner: &str,
        id: &str,
        progress: DownloadProgress,
    ) -> Result<()> {
        ensure!(matches!(
            progress,
            DownloadProgress::Paused
                | DownloadProgress::NeedsSource
                | DownloadProgress::NeedsRestart
                | DownloadProgress::ReadyToDeliver { .. }
        ));
        let verified = matches!(progress, DownloadProgress::ReadyToDeliver { .. });
        self.update(owner, id, |task| {
            ensure!(
                task.progress == DownloadProgress::Downloading,
                "download is not running"
            );
            if matches!(progress, DownloadProgress::ReadyToDeliver { .. }) {
                task.checkpoint = None;
            }
            task.progress = progress;
            Ok(())
        })?;
        if verified {
            self.delete_source(id)?;
            self.delivery_changed.notify_one();
            self.network_delivery_changed.notify_one();
        }
        Ok(())
    }

    fn update(
        &self,
        owner: &str,
        id: &str,
        edit: impl FnOnce(&mut DownloadTask) -> Result<()>,
    ) -> Result<()> {
        self.edit_state(|next| edit(owned_task(next, owner, id)?))
    }

    fn edit_state<T>(&self, edit: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        let mut current = self.state.lock().expect("download state lock");
        let mut next = current.clone();
        let result = edit(&mut next)?;
        Self::write(&self.path, &next)?;
        *current = next;
        Ok(result)
    }

    fn write(path: &Path, state: &State) -> Result<()> {
        let bytes = serde_json::to_vec(state)?;
        ensure!(
            bytes.len() as u64 <= STATE_LIMIT,
            "download storage capacity reached"
        );
        write_private(path, &bytes)
    }
}

fn owned_task<'a>(state: &'a mut State, owner: &str, id: &str) -> Result<&'a mut DownloadTask> {
    state
        .tasks
        .get_mut(id)
        .filter(|task| task.owner == owner)
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound).into())
}

fn clears_download_source(progress: &DownloadProgress) -> bool {
    matches!(
        progress,
        DownloadProgress::ReadyToDeliver { .. }
            | DownloadProgress::NeedsDestination { .. }
            | DownloadProgress::Publishing { .. }
            | DownloadProgress::NeedsVerification { .. }
            | DownloadProgress::Completed
            | DownloadProgress::Cancelled
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(token: &str) -> DownloadSourceInput {
        DownloadSourceInput {
            url: format!("https://example.org/file?token={token}").into(),
            cookie: String::new().into(),
            authorization: String::new().into(),
            user_agent: String::new().into(),
            connections: DEFAULT_DOWNLOAD_CONNECTIONS,
            headers: Default::default(),
        }
    }

    fn target(path: &Path) -> DownloadTarget {
        DownloadTarget {
            endpoint: DownloadEndpoint::Local,
            directory: path.to_string_lossy().into_owned(),
            file_name: "fixture.bin".into(),
        }
    }

    #[test]
    fn protected_admission_is_durable_private_and_idempotent() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = target(root.path());
        let store = DownloadStore::load(root.path())?;
        let task =
            store.admit_with_source("owner", "request", target.clone(), true, source("first"))?;
        assert!(store.load_source("owner", &task.id)?.is_some());
        let state = std::fs::read_to_string(&store.path)?;
        assert!(!state.contains("example.org") && !state.contains("token=first"));

        drop(store);
        let store = DownloadStore::load(root.path())?;
        let retry =
            store.admit_with_source("owner", "request", target.clone(), true, source("first"))?;
        assert_eq!(task.id, retry.id);
        for (start, token) in [(true, "changed"), (false, "first")] {
            let error = store
                .admit_with_source("owner", "request", target.clone(), start, source(token))
                .unwrap_err();
            assert!(error.is::<AdmissionConflict>());
        }
        let another =
            store.admit_with_source("other", "request", target, true, source("changed"))?;
        assert_ne!(task.id, another.id);
        assert!(store.get("other", &task.id).is_none());
        assert_eq!(
            store.load_source("owner", &task.id)?.unwrap().url.as_str(),
            "https://example.org/file?token=first"
        );
        Ok(())
    }

    #[test]
    fn protected_admission_cleans_up_before_retry_and_after_interruption() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = DownloadStore::load(root.path())?;
        let target = target(root.path());
        std::fs::create_dir(&store.path)?;
        assert!(
            store
                .admit_with_source("owner", "request", target.clone(), true, source("first"))
                .is_err()
        );
        assert!(store.queued_sources().is_empty());
        let directory = store.path.parent().unwrap();
        for entry in std::fs::read_dir(directory)? {
            assert!(!entry?.path().join("source.bin").exists());
        }
        std::fs::remove_dir(&store.path)?;

        let mut staged =
            store.admit_with_source("owner", "request", target.clone(), true, source("first"))?;
        let committed = staged.id.clone();
        staged.id = random_id(16);
        store.write_source(&staged, source("uncommitted"), &store.source_cipher(false)?)?;
        let orphan = directory.join(&staged.id);
        assert!(orphan.join("source.bin").is_file());
        drop(store);
        let reopened = DownloadStore::load(root.path())?;
        assert!(!orphan.exists());
        assert!(reopened.load_source("owner", &committed)?.is_some());
        assert_eq!(
            reopened
                .admit_with_source("owner", "request", target, true, source("first"))?
                .id,
            committed
        );
        Ok(())
    }

    #[test]
    fn source_controls_stop_only_the_owned_attempt_and_keep_its_stage_safe() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = DownloadStore::load(root.path())?;
        let target = target(root.path());
        let task =
            store.admit_with_source("owner", "first", target.clone(), true, source("first"))?;
        let other = store.admit_with_source("other", "other", target, true, source("other"))?;
        let first = store.begin_download("owner", &task.id)?;
        let unrelated = store.begin_download("other", &other.id)?;

        assert!(store.pause_download("other", &task.id).is_err());
        assert!(store.cancel_download("other", &task.id).is_err());
        assert!(!first.cancel.is_cancelled());
        let directory = store.stage_directory("owner", &task.id)?;
        let marker = directory.join("range-0-1");
        std::fs::write(&marker, b"ab")?;

        store.pause_download("owner", &task.id)?;
        assert!(first.cancel.is_cancelled() && !unrelated.cancel.is_cancelled());
        assert_eq!(
            store.get("owner", &task.id).unwrap().progress,
            DownloadProgress::Paused
        );
        assert!(marker.is_file());
        store.queue_download("owner", &task.id)?;
        assert!(store.begin_download("owner", &task.id).is_err());
        drop(first);

        let retry = store.begin_download("owner", &task.id)?;
        assert!(!retry.cancel.is_cancelled() && marker.is_file());
        store.cancel_download("owner", &task.id)?;
        assert!(retry.cancel.is_cancelled() && !unrelated.cancel.is_cancelled());
        assert!(marker.is_file());
        assert!(
            store
                .finish_source("owner", &task.id, DownloadProgress::Paused)
                .is_err()
        );
        drop(retry);
        assert!(!directory.exists());
        assert_eq!(
            store.get("owner", &task.id).unwrap().progress,
            DownloadProgress::Cancelled
        );
        assert!(store.queue_download("owner", &task.id).is_err());
        store.cancel_download("owner", &task.id)?;
        drop(unrelated);
        Ok(())
    }

    #[test]
    fn replacing_source_preserves_ranges_until_restart_is_confirmed() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = DownloadStore::load(root.path())?;
        let task = store.admit_with_source(
            "owner",
            "first",
            target(root.path()),
            true,
            source("first"),
        )?;
        let attempt = store.begin_download("owner", &task.id)?;
        let checkpoint = DownloadCheckpoint {
            resource_sha256: [1; 32],
            validator_sha256: [2; 32],
            length: 2,
            ranges: vec![ConfirmedRange {
                first: 0,
                last: 1,
                sha256: [3; 32],
            }],
        };
        store.save_checkpoint("owner", &task.id, checkpoint.clone())?;
        store.finish_source("owner", &task.id, DownloadProgress::NeedsRestart)?;
        drop(attempt);

        store.save_source("owner", &task.id, source("new"))?;
        assert!(store.restart_download("different-owner", &task.id).is_err());
        store.queue_download("owner", &task.id)?;
        assert_eq!(
            store.get("owner", &task.id).unwrap().checkpoint,
            Some(checkpoint)
        );
        let resumed = store.begin_download("owner", &task.id)?;
        store.finish_source("owner", &task.id, DownloadProgress::NeedsRestart)?;
        drop(resumed);
        store.restart_download("owner", &task.id)?;
        let restarted = store.get("owner", &task.id).unwrap();
        assert_eq!(restarted.progress, DownloadProgress::Queued);
        assert!(restarted.checkpoint.is_none());
        assert!(
            store
                .load_source("owner", &task.id)?
                .unwrap()
                .url
                .ends_with("token=new")
        );
        Ok(())
    }

    #[test]
    fn restart_preserves_owner_admission_target_and_confirmed_ranges() -> Result<()> {
        let root = tempfile::tempdir()?;
        let target = DownloadTarget {
            endpoint: DownloadEndpoint::Local,
            directory: root.path().to_string_lossy().into_owned(),
            file_name: "fixture.bin".into(),
        };
        let open = || {
            use crate::{
                management::server::App,
                runtime::{
                    access::Credentials,
                    config::{Config, Settings},
                },
            };
            App::new(
                Config {
                    data_dir: root.path().into(),
                    settings: Settings {
                        web_root: root.path().into(),
                        bind_address: None,
                        port: 0,
                        allowed_origins: String::new(),
                    },
                },
                Credentials::load(root.path())?,
            )
        };
        let app = open()?;
        let store = &app.downloads;
        let task = store.admit("owner", "request", [1; 32], target.clone(), true)?;
        let deferred = store.admit("owner", "later", [2; 32], target.clone(), false)?;
        store.begin_download("owner", &task.id)?;
        let checkpoint = DownloadCheckpoint {
            resource_sha256: [3; 32],
            validator_sha256: [4; 32],
            length: 100,
            ranges: vec![ConfirmedRange {
                first: 50,
                last: 99,
                sha256: [5; 32],
            }],
        };
        assert!(
            store
                .save_checkpoint("other", &task.id, checkpoint.clone())
                .is_err()
        );
        store.save_checkpoint("owner", &task.id, checkpoint.clone())?;
        drop(app);
        let app = open()?;
        let store = &app.downloads;
        let retried = store.admit("owner", "request", [1; 32], target.clone(), true)?;
        assert_eq!(retried.id, task.id);
        assert_eq!(retried.target, target);
        assert_eq!(retried.checkpoint, Some(checkpoint));
        assert_eq!(retried.progress, DownloadProgress::Queued);
        assert_eq!(
            store.get("owner", &deferred.id).unwrap().progress,
            DownloadProgress::WaitingToStart
        );
        assert!(store.get("other", &task.id).is_none());
        assert!(
            store
                .admit("owner", "request", [6; 32], target, true)
                .is_err()
        );
        Ok(())
    }
}

use crate::{
    runtime::{config, instance_lock::desktop_data_dir},
    storage::{files::open_parent_nofollow, remote::s3::ObjectDigest},
};
use anyhow::{Context, Result, bail, ensure};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
};

const FILE_LIMIT: usize = 64 * 1024 * 1024;
pub(super) const VERSION: u32 = 1;

pub(super) fn private_file(path: &Path, limit: usize) -> Result<Vec<u8>> {
    let (dir, name, _) = open_parent_nofollow(path)?;
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true).follow(FollowSymlinks::No);
    // Refuse FIFOs and devices without letting their open block the caller.
    use cap_std::fs::OpenOptionsExt as _;
    options.custom_flags(libc::O_NONBLOCK);
    let file = dir.open_with(name, &options)?.into_std();
    let metadata = file.metadata()?;
    ensure!(
        metadata.is_file()
            && metadata.uid() == nix::unistd::geteuid().as_raw()
            && metadata.mode() & 0o077 == 0,
        "private file must be owned by the current user and owner-only"
    );
    ensure!(metadata.len() <= limit as u64, "private file exceeds limit");
    let mut buffer = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut buffer)?;
    ensure!(buffer.len() <= limit, "private file exceeds limit");
    Ok(buffer)
}

fn private_dir(path: &Path, create: bool) -> Result<()> {
    if create {
        match fs::DirBuilder::new().mode(0o700).create(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir() && meta.uid() == nix::unistd::geteuid().as_raw() && meta.mode() & 0o077 == 0,
        "protected copy directory must be owned by the current user and owner-only"
    );
    if create {
        sync_parent(path)?;
    }
    Ok(())
}

fn sync_parent(path: &Path) -> Result<()> {
    File::open(path.parent().context("missing state parent")?)?.sync_all()?;
    Ok(())
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.uid() == nix::unistd::geteuid().as_raw()
            && meta.mode() & 0o077 == 0
            && meta.len() <= FILE_LIMIT as u64,
        "invalid protected copy state file"
    );
    let mut bytes = Vec::new();
    file.take(FILE_LIMIT as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= FILE_LIMIT, "state exceeds size limit");
    Ok(serde_json::from_slice(&bytes)?)
}

fn write(path: &Path, value: &impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    ensure!(bytes.len() <= FILE_LIMIT, "state exceeds size limit");
    config::write_private(path, &bytes)?;
    sync_parent(path)
}

pub(super) struct Root {
    // Pin the verified directory even if an ancestor is renamed while we run.
    _directory: File,
    path: PathBuf,
}

impl Root {
    pub(super) fn open(path: &Path, create: bool) -> Result<Self> {
        let (parent, leaf, absolute) = open_parent_nofollow(path)?;
        let directory = parent.open_dir_nofollow(leaf)?.into_std_file();
        let meta = directory.metadata()?;
        ensure!(
            meta.uid() == nix::unistd::geteuid().as_raw() && meta.mode() & 0o077 == 0,
            "data directory must be owned by the current user and owner-only"
        );
        let canonical = config::canonical_path(&absolute)?;
        let desktop = desktop_data_dir()?;
        let desktop = config::canonical_path(&desktop).unwrap_or(desktop);
        ensure!(
            !canonical.starts_with(desktop),
            "choose a Headless data directory"
        );
        let path = PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()))
            .join("protected-copy");
        private_dir(&path, create)?;
        File::open(&path)?.sync_all()?;
        Ok(Self {
            _directory: directory,
            path,
        })
    }

    pub(super) fn lock_path(&self) -> PathBuf {
        self.path.join("copy.lock")
    }

    pub(super) fn qualification_path(&self) -> PathBuf {
        self.path.join("qualification.json")
    }

    pub(super) fn sandbox(&self) -> &Path {
        &self.path
    }

    pub(super) fn read_qualification(&self) -> Result<Qualification> {
        let value: Qualification = read(&self.qualification_path())?;
        ensure!(
            value.version == VERSION,
            "unsupported qualification version"
        );
        Ok(value)
    }

    pub(super) fn save_qualification(&self, value: &Qualification) -> Result<()> {
        write(&self.qualification_path(), value)
    }

    pub(super) fn batch(&self, id: &str, new: Option<&Batch>) -> Result<StoredBatch> {
        let path = self.path.join("batches");
        private_dir(&path, new.is_some())?;
        let path = path.join(id);
        private_dir(&path, new.is_some())?;
        let manifest = path.join("manifest.json");
        if let Some(batch) = new {
            match fs::symlink_metadata(&manifest) {
                Ok(_) => bail!("batch already exists"),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            write(&manifest, batch)?;
        }
        let batch: Batch = read(&manifest)?;
        ensure!(
            batch.version == VERSION && batch.batch_id == id,
            "invalid batch header"
        );
        Ok(StoredBatch { path, batch })
    }

    pub(super) fn batch_exists(&self, id: &str) -> Result<bool> {
        let batches = self.path.join("batches");
        match fs::symlink_metadata(&batches) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            other => {
                other?;
            }
        }
        private_dir(&batches, false)?;
        let batch = batches.join(id);
        match fs::symlink_metadata(&batch) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            other => {
                other?;
            }
        }
        private_dir(&batch, false)?;
        Ok(match fs::symlink_metadata(batch.join("manifest.json")) {
            Ok(_) => true,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error.into()),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Qualification {
    pub version: u32,
    pub target: String,
    pub verified_at: i64,
    pub direct: bool,
    pub multipart: bool,
    pub readback: bool,
    pub missing: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Batch {
    pub version: u32,
    pub batch_id: String,
    pub scope: String,
    pub files: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    pub relative_path: String,
    pub key: Option<String>,
    pub reason: Option<Reason>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Reason {
    AwaitingProcessing,
    UnsafeSourcePath,
    UnmappableName,
    SourceSharingConflict,
    SourceUnreadableOrChanged,
    SourceVersionChanged,
    SourceStagingFailed,
    TargetConflict,
    TargetUnavailable,
    SubmissionUncertain,
    NotSubmitted,
    PreviouslyConfirmedTargetChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Status {
    Pending,
    NotSubmitted,
    NeedsReview,
    Copied,
    Matched,
    Conflict,
    SourceUnavailable,
}

impl Status {
    pub(super) fn complete(self) -> bool {
        matches!(self, Self::Copied | Self::Matched)
    }
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::NotSubmitted => "not_submitted",
            Self::NeedsReview => "needs_review",
            Self::Copied => "copied",
            Self::Matched => "matched",
            Self::Conflict => "conflict",
            Self::SourceUnavailable => "source_unavailable",
        }
    }
}

impl Reason {
    pub(super) fn description(self) -> &'static str {
        match self {
            Self::AwaitingProcessing => "the batch has not started processing this file",
            Self::UnsafeSourcePath => {
                "source item resolves outside the allowed share or is a reparse point"
            }
            Self::UnmappableName => {
                "source name cannot be mapped losslessly inside the copy prefix"
            }
            Self::SourceSharingConflict => "another SMB handle prevents a stable read",
            Self::SourceUnreadableOrChanged => "source file could not be read as a stable version",
            Self::SourceVersionChanged => "source file differs from its recorded version",
            Self::SourceStagingFailed => "unable to stage the source in the private data directory",
            Self::TargetConflict => "an existing target has different content",
            Self::TargetUnavailable => "target contents could not be verified",
            Self::SubmissionUncertain => "the previous target submission has no conclusive result",
            Self::NotSubmitted => "the target submission did not occur",
            Self::PreviouslyConfirmedTargetChanged => "the previously confirmed target has changed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fingerprint {
    pub size: u64,
    pub sha256: [u8; 32],
}

impl Fingerprint {
    pub(super) fn matches(&self, digest: &ObjectDigest) -> bool {
        self.size == digest.size && self.sha256 == digest.sha256
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub version: u32,
    pub index: usize,
    pub source: Option<Fingerprint>,
    pub status: Status,
    pub reason: Option<Reason>,
    pub attempts: u64,
    pub submission: Submission,
    pub upload_id: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Submission {
    NotSent,
    Unknown,
    Accepted,
    Rejected,
}

pub(super) struct StoredBatch {
    path: PathBuf,
    pub batch: Batch,
}

impl StoredBatch {
    fn record_path(&self, index: usize) -> PathBuf {
        self.path.join(format!("file-{index}.json"))
    }

    pub(super) fn read(&self, index: usize) -> Result<Record> {
        let entry = self
            .batch
            .files
            .get(index)
            .context("file is absent from batch")?;
        let path = self.record_path(index);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Record {
                    version: VERSION,
                    index,
                    source: None,
                    status: if entry.reason.is_some() {
                        Status::SourceUnavailable
                    } else {
                        Status::Pending
                    },
                    reason: entry.reason.or(Some(Reason::AwaitingProcessing)),
                    attempts: 0,
                    submission: Submission::NotSent,
                    upload_id: None,
                });
            }
            other => {
                other?;
            }
        }
        let record: Record = read(&path)?;
        ensure!(
            record.version == VERSION
                && record.index == index
                && (!record.status.complete() && record.status != Status::NeedsReview
                    || record.source.is_some())
                && (record.submission == Submission::NotSent
                    || (record.status == Status::NeedsReview && record.attempts > 0))
                && (record.status.complete() || record.reason.is_some())
                && record
                    .upload_id
                    .as_ref()
                    .is_none_or(|id| !id.is_empty() && id.len() <= 64 * 1024),
            "invalid file record"
        );
        Ok(record)
    }

    pub(super) fn write(&self, record: &Record) -> Result<()> {
        write(&self.record_path(record.index), record)
    }
}

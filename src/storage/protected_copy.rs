mod state;

use crate::{
    runtime::{config::random_id, instance_lock::InstanceLock},
    storage::remote::{
        endpoint,
        http_directory::root_url,
        s3::{CommitOutcome, ObjectDigest, S3, UploadEvent},
        safe_segment,
        smb::{ProtectedSourceError, Smb},
    },
};
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use state::{
    Batch, Entry, Fingerprint, Qualification, Reason, Record, Root, Status, StoredBatch,
    Submission, VERSION,
};
use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};
use tokio::{
    fs::File,
    io::{AsyncReadExt, AsyncSeekExt, SeekFrom},
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;
use zeroize::{Zeroize, Zeroizing};

const PROBE: &str = "_folderspan-a0-probe";
const PROFILE_LIMIT: usize = 64 * 1024;
const USAGE: &str = "protected-copy qualify --data-dir PATH --profile FILE
protected-copy start --data-dir PATH --profile FILE --batch ID
protected-copy status --data-dir PATH --batch ID
protected-copy resume --data-dir PATH --profile FILE --batch ID";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Qualify,
    Start,
    Status,
    Resume,
}

struct Command {
    action: Action,
    data: PathBuf,
    profile: Option<PathBuf>,
    batch: Option<String>,
}

impl Command {
    fn parse(mut args: impl Iterator<Item = String>) -> Option<Self> {
        let action = match args.next()?.as_str() {
            "qualify" => Action::Qualify,
            "start" => Action::Start,
            "status" => Action::Status,
            "resume" => Action::Resume,
            _ => return None,
        };
        let (mut data, mut profile, mut batch) = (None, None, None);
        while let Some(flag) = args.next() {
            let value = args
                .next()
                .filter(|v| !v.is_empty() && !v.starts_with("--"))?;
            match flag.as_str() {
                "--data-dir" if data.is_none() => data = Some(PathBuf::from(value)),
                "--profile" if profile.is_none() => profile = Some(PathBuf::from(value)),
                "--batch" if batch.is_none() && batch_id(&value) => batch = Some(value),
                _ => return None,
            }
        }
        if profile.is_some() != (action != Action::Status)
            || batch.is_some() != (action != Action::Qualify)
        {
            return None;
        }
        Some(Self {
            action,
            data: data?,
            profile,
            batch,
        })
    }
}

fn batch_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profile {
    smb: SourceProfile,
    s3: TargetProfile,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceProfile {
    host: String,
    share: String,
    username: String,
    password: Zeroizing<String>,
    #[serde(default)]
    domain: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct TargetProfile {
    endpoint: String,
    region: String,
    bucket: String,
    prefix: String,
    access_key_id: Zeroizing<String>,
    secret_access_key: Zeroizing<String>,
    #[serde(default)]
    force_path_style: bool,
    #[serde(default)]
    session_token: Zeroizing<String>,
    #[serde(default)]
    ca_certificate: Option<String>,
}

struct Connection {
    smb: Smb,
    s3: S3,
    prefix: String,
    scope: String,
    qualification: String,
}

fn identity(data: &Value) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(data)?)))
}

fn component(name: &str) -> bool {
    safe_segment(name)
        && name == name.trim()
        && !name.ends_with('.')
        && !name.contains(':')
        && !name.chars().any(char::is_control)
}

impl Connection {
    fn load(path: &Path) -> Result<Self> {
        let contents = Zeroizing::new(state::private_file(path, PROFILE_LIMIT)?);
        let Profile { smb, s3 } = serde_json::from_slice(&contents)?;
        let (smb_host, smb_port) = endpoint(&smb.host, 445)?;
        let smb_address = if smb_host.contains(':') {
            format!("[{smb_host}]:{smb_port}")
        } else {
            format!("{smb_host}:{smb_port}")
        };
        ensure!(
            component(&smb.share) && !smb.username.trim().is_empty(),
            "invalid SMB source"
        );
        let s3_url = root_url(&s3.endpoint)?;
        ensure!(
            s3_url.scheme() == "https"
                && s3_url.path() == "/"
                && s3_url.query().is_none()
                && s3_url.fragment().is_none(),
            "S3 endpoint must be a HTTPS origin"
        );
        ensure!(
            !s3.bucket.is_empty()
                && s3
                    .bucket
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b".-_".contains(&byte))
                && !s3.region.is_empty()
                && s3
                    .region
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                && !s3.access_key_id.trim().is_empty()
                && !s3.secret_access_key.trim().is_empty(),
            "invalid S3 bucket, region, or credentials"
        );
        ensure!(
            s3.prefix.len() <= 960 && s3.prefix.split('/').all(component),
            "invalid S3 isolated prefix"
        );
        let target_binding = json!([
            s3_url.as_str(),
            s3.region,
            s3.bucket,
            s3.prefix,
            s3.force_path_style,
            s3.ca_certificate
                .as_ref()
                .map(|pem| hex::encode(Sha256::digest(pem))),
        ]);
        let scope = identity(&json!([
            smb_address,
            smb.share,
            smb.domain,
            smb.username,
            target_binding
        ]))?;
        let qualification = identity(&json!([
            target_binding,
            s3.access_key_id.trim(),
            hex::encode(Sha256::digest(s3.secret_access_key.as_bytes())),
            hex::encode(Sha256::digest(s3.session_token.as_bytes())),
        ]))?;
        let source = Smb::new(
            &smb_address,
            &smb.username,
            &smb.password,
            "/",
            &json!({"smb": {"share": smb.share, "domain": smb.domain}}),
        )?;
        let mut extras = json!({"s3": {
            "bucket": s3.bucket, "region": s3.region,
            "forcePathStyle": s3.force_path_style, "sessionToken": s3.session_token.as_str(),
        }});
        let target = S3::new(
            s3_url.as_str(),
            &s3.access_key_id,
            &s3.secret_access_key,
            "/",
            &extras,
        );
        if let Some(Value::String(token)) = extras["s3"].get_mut("sessionToken") {
            token.zeroize();
        }
        let mut target = target?;
        if let Some(pem) = s3.ca_certificate {
            target = target.with_protected_ca(pem.as_bytes())?;
        }
        Ok(Self {
            smb: source,
            s3: target,
            prefix: s3.prefix,
            scope,
            qualification,
        })
    }

    fn target_key(&self, relative: &str) -> Result<String> {
        ensure!(
            relative.split('/').count() <= 256
                && relative.split('/').all(component)
                && relative.split('/').next() != Some(PROBE),
            "invalid source-relative path"
        );
        let key = format!("{}/{relative}", self.prefix);
        self.s3.check_protected_key(&key)?;
        Ok(key)
    }

    async fn select(&self, id: &str) -> Result<Batch> {
        let mut folders = vec![String::new()];
        let mut visited = HashSet::new();
        let mut files = BTreeMap::new();
        while let Some(parent) = folders.pop() {
            for entry in self.smb.list_protected_source(&parent).await? {
                let relative = if parent.is_empty() {
                    entry.name.clone()
                } else {
                    format!("{parent}/{}", entry.name)
                };
                ensure!(
                    visited.insert(relative.clone()),
                    "duplicate SMB relative path"
                );
                ensure!(
                    visited.len() <= 500_000,
                    "copy selection exceeds entry limit"
                );
                let (key, reason) = if entry.is_symbolic_link || !entry.is_symbolic_link_known {
                    (None, Some(Reason::UnsafeSourcePath))
                } else if !component(&entry.name) {
                    (None, Some(Reason::UnmappableName))
                } else {
                    match self.target_key(&relative) {
                        Ok(_) if entry.is_directory => {
                            folders.push(relative);
                            continue;
                        }
                        Ok(key) => (Some(key), None),
                        Err(_) => (None, Some(Reason::UnmappableName)),
                    }
                };
                files.insert(
                    relative.clone(),
                    Entry {
                        relative_path: relative,
                        key,
                        reason,
                    },
                );
            }
        }
        Ok(Batch {
            version: VERSION,
            batch_id: id.to_owned(),
            scope: self.scope.clone(),
            files: files.into_values().collect(),
        })
    }
}

async fn stage(source: &Smb, root: &Root, relative: &str) -> Result<(File, Fingerprint)> {
    let mut file = File::from_std(tempfile::tempfile_in(root.sandbox())?);
    let (size, sha256) = source.copy_protected_source(relative, &mut file).await?;
    file.seek(SeekFrom::Start(0)).await?;
    Ok((file, Fingerprint { size, sha256 }))
}

async fn send_file(
    s3: &S3,
    key: &str,
    size: u64,
    mut file: File,
    checkpoint: &mut (dyn FnMut(UploadEvent<'_>) -> Result<()> + Send),
) -> Result<CommitOutcome> {
    let (sender, receiver) = mpsc::channel(1);
    let pump = tokio::spawn(async move {
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let n = file.read(&mut buffer).await?;
            if n == 0 || sender.send(buffer[..n].to_vec()).await.is_err() {
                return Ok::<_, std::io::Error>(());
            }
        }
    });
    let result = s3
        .upload_protected(key, size, receiver, &CancellationToken::new(), checkpoint)
        .await;
    if matches!(result, Ok(CommitOutcome::Submitted)) {
        pump.await??;
    } else {
        pump.abort();
        let _ = pump.await;
    }
    result
}

async fn probe_sample(
    s3: &S3,
    root: &Root,
    key: &str,
    size: u64,
    byte: u8,
) -> Result<(CommitOutcome, Fingerprint)> {
    let mut file = File::from_std(tempfile::tempfile_in(root.sandbox())?);
    use tokio::io::AsyncWriteExt;
    let block = vec![byte; 64 * 1024];
    let mut hash = Sha256::new();
    let mut remaining = size;
    while remaining > 0 {
        let count = remaining.min(block.len() as u64) as usize;
        file.write_all(&block[..count]).await?;
        hash.update(&block[..count]);
        remaining -= count as u64;
    }
    file.flush().await?;
    file.seek(SeekFrom::Start(0)).await?;
    let outcome = send_file(s3, key, size, file, &mut |_| Ok(())).await?;
    Ok((
        outcome,
        Fingerprint {
            size,
            sha256: hash.finalize().into(),
        },
    ))
}

async fn verify_probe(s3: &S3, root: &Root, key: &str, size: u64) -> Result<()> {
    let (created, expected) = probe_sample(s3, root, key, size, 17).await?;
    ensure!(created == CommitOutcome::Submitted, "probe creation failed");
    let first = s3
        .protected_digest(key)
        .await?
        .context("probe object is missing")?;
    ensure!(expected.matches(&first), "probe content differs");

    let (rejected, _) = probe_sample(s3, root, key, size, 31).await?;
    ensure!(
        rejected == CommitOutcome::Rejected,
        "same-name probe write was not rejected"
    );
    let second = s3
        .protected_digest(key)
        .await?
        .context("probe object is missing")?;
    ensure!(first == second, "same-name probe changed the target");
    Ok(())
}

async fn qualify(root: &Root, c: &Connection) -> Result<(i32, Value)> {
    let mut receipt = Qualification {
        version: VERSION,
        target: c.qualification.clone(),
        verified_at: chrono::Utc::now().timestamp(),
        direct: false,
        multipart: false,
        readback: false,
        missing: false,
    };
    root.save_qualification(&receipt)?;
    let space = format!("{}/{PROBE}/{}", c.prefix, random_id(16));
    let missing = format!("{space}/missing");
    let failure = |reason: &str, probe_keys: Vec<String>| {
        (
            diagnostic("target qualification failed; batch writes are disabled", 2),
            json!({"qualified": false, "reasonCode": reason, "probeKeys": probe_keys}),
        )
    };
    if !matches!(c.s3.protected_digest(&missing).await, Ok(None)) {
        return Ok(failure("missing_check_failed", vec![]));
    }
    receipt.missing = true;
    let mut probe_keys = Vec::new();
    for (kind, size, result) in [
        ("direct", 4096, &mut receipt.direct),
        ("multipart", 16 * 1024 * 1024, &mut receipt.multipart),
    ] {
        let key = format!("{space}/{kind}");
        let verified = verify_probe(&c.s3, root, &key, size).await;
        probe_keys.push(key);
        if verified.is_err() {
            return Ok(failure(&format!("{kind}_probe_failed"), probe_keys));
        }
        *result = true;
    }
    receipt.readback = true;
    root.save_qualification(&receipt)?;
    Ok((0, json!({"qualified": true, "probeKeys": probe_keys})))
}

fn require_qualified(root: &Root, c: &Connection) -> Result<()> {
    let proof = root.read_qualification()?;
    ensure!(
        proof.target == c.qualification
            && proof.direct
            && proof.multipart
            && proof.readback
            && proof.missing,
        "qualification does not match current target"
    );
    Ok(())
}

fn observe(
    record: &mut Record,
    expected: &Fingerprint,
    target: Result<Option<ObjectDigest>>,
    success: Status,
) {
    match target {
        Ok(Some(digest)) => {
            record.submission = Submission::NotSent;
            if expected.matches(&digest) {
                record.status = success;
                record.reason = None;
            } else {
                record.status = Status::Conflict;
                record.reason = Some(Reason::TargetConflict);
            }
        }
        _ if record.submission != Submission::NotSent => {
            record.status = Status::NeedsReview;
            record.reason = Some(if record.submission == Submission::Unknown {
                Reason::SubmissionUncertain
            } else {
                Reason::TargetUnavailable
            });
        }
        other => {
            record.status = Status::NotSubmitted;
            record.reason = Some(if other.is_ok() {
                Reason::NotSubmitted
            } else {
                Reason::TargetUnavailable
            });
        }
    }
}

async fn process_item(
    root: &Root,
    c: &Connection,
    batch: &StoredBatch,
    index: usize,
) -> Result<()> {
    let entry = &batch.batch.files[index];
    let Some(key) = &entry.key else {
        return Ok(());
    };
    let mut record = batch.read(index)?;
    if record.status.complete() {
        let expected = record.source.as_ref().context("missing confirmed source")?;
        match c.s3.protected_digest(key).await {
            Ok(Some(digest)) if expected.matches(&digest) => record.reason = None,
            Ok(_) => record.reason = Some(Reason::PreviouslyConfirmedTargetChanged),
            Err(_) => record.reason = Some(Reason::TargetUnavailable),
        }
        return batch.write(&record);
    }
    if record.status == Status::Conflict {
        return Ok(());
    }
    if record.submission != Submission::NotSent {
        let source = record.source.context("missing unconfirmed source")?;
        let success = if record.submission == Submission::Accepted {
            Status::Copied
        } else {
            Status::Matched
        };
        observe(
            &mut record,
            &source,
            c.s3.protected_digest(key).await,
            success,
        );
        return batch.write(&record);
    }

    let (file, version) = match stage(&c.smb, root, &entry.relative_path).await {
        Ok(value) => value,
        Err(error) => {
            record.status = Status::SourceUnavailable;
            record.reason = Some(match error.downcast_ref::<ProtectedSourceError>() {
                Some(ProtectedSourceError::UnsafePath) => Reason::UnsafeSourcePath,
                Some(ProtectedSourceError::SharingConflict) => Reason::SourceSharingConflict,
                None if error.downcast_ref::<std::io::Error>().is_some() => {
                    Reason::SourceStagingFailed
                }
                None => Reason::SourceUnreadableOrChanged,
            });
            return batch.write(&record);
        }
    };
    if record
        .source
        .as_ref()
        .is_some_and(|expected| expected != &version)
    {
        record.status = Status::SourceUnavailable;
        record.reason = Some(Reason::SourceVersionChanged);
        return batch.write(&record);
    }
    observe(
        &mut record,
        &version,
        c.s3.protected_digest(key).await,
        Status::Matched,
    );
    if record.reason != Some(Reason::NotSubmitted) {
        record.source = Some(version);
        return batch.write(&record);
    }
    if let Some(id) = &record.upload_id {
        if c.s3.abort_protected_upload(key, id).await.is_err() {
            record.reason = Some(Reason::TargetUnavailable);
            record.source = Some(version);
            return batch.write(&record);
        }
        record.upload_id = None;
    }

    let size = version.size;
    record.source = Some(version);
    record.attempts = record
        .attempts
        .checked_add(1)
        .context("invalid attempts count")?;
    batch.write(&record)?;
    let mut state_error = false;
    let outcome = send_file(&c.s3, key, size, file, &mut |event| {
        match event {
            UploadEvent::Opened(id) => record.upload_id = Some(id.to_owned()),
            UploadEvent::BeforeCommit => {
                record.submission = Submission::Unknown;
                record.status = Status::NeedsReview;
                record.reason = Some(Reason::SubmissionUncertain);
            }
        }
        let result = batch.write(&record);
        if result.is_err() {
            state_error = true;
        }
        result
    })
    .await;
    ensure!(!state_error, "failed to persist submit checkpoint");
    match outcome {
        Ok(CommitOutcome::Submitted) => {
            record.upload_id = None;
            record.submission = Submission::Accepted;
            observe(
                &mut record,
                &version,
                c.s3.protected_digest(key).await,
                Status::Copied,
            );
        }
        Ok(CommitOutcome::Rejected) => {
            record.submission = Submission::Rejected;
            observe(
                &mut record,
                &version,
                c.s3.protected_digest(key).await,
                Status::Matched,
            );
        }
        Ok(CommitOutcome::Unknown) => {}
        Err(error) => {
            ensure!(record.submission == Submission::NotSent, error);
        }
    }
    batch.write(&record)
}

fn summary(batch: &StoredBatch) -> Result<(bool, Value)> {
    let mut counts = BTreeMap::new();
    let mut files = Vec::new();
    let mut complete = true;
    for (index, entry) in batch.batch.files.iter().enumerate() {
        let record = batch.read(index)?;
        complete &= record.status.complete() && record.reason.is_none();
        *counts.entry(record.status.name()).or_insert(0usize) += 1;
        files.push(json!({
            "relativePath": entry.relative_path,
            "status": record.status.name(),
            "reasonCode": record.reason,
            "description": record.reason.map(Reason::description),
        }));
    }
    Ok((
        complete,
        json!({"batchId":batch.batch.batch_id,"counts":counts,"files":files}),
    ))
}

fn diagnostic(msg: &str, code: i32) -> i32 {
    eprintln!("{msg}");
    code
}

async fn execute(command: Command) -> Result<(i32, Value)> {
    let c = match command.profile {
        Some(ref path) => match Connection::load(path) {
            Ok(connection) => Some(connection),
            Err(_) => {
                return Ok((
                    diagnostic("invalid private copy profile or storage scope", 2),
                    Value::Null,
                ));
            }
        },
        None => None,
    };
    let root = match Root::open(&command.data, command.action != Action::Status) {
        Ok(root) => root,
        Err(_) => {
            return Ok((
                diagnostic("data directory or protected copy state is unavailable", 2),
                Value::Null,
            ));
        }
    };
    if command.action == Action::Status {
        let batch = root.batch(command.batch.as_deref().context("missing batch")?, None)?;
        return Ok((0, summary(&batch)?.1));
    }
    let _guard = match InstanceLock::acquire(&root.lock_path()) {
        Ok(guard) => guard,
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .and_then(std::io::Error::raw_os_error)
                .is_some_and(|code| matches!(code, libc::EACCES | libc::EAGAIN)) =>
        {
            let id = command.batch.as_deref();
            let result = match id.and_then(|id| root.batch(id, None).ok()) {
                Some(batch) => summary(&batch)?.1,
                None => json!({"batchId": id, "busy": true}),
            };
            return Ok((diagnostic("protected copy already running", 3), result));
        }
        Err(error) => return Err(error),
    };
    let c = c.context("missing profile")?;
    if command.action == Action::Qualify {
        return qualify(&root, &c).await;
    }
    if require_qualified(&root, &c).is_err() {
        return Ok((
            diagnostic(
                "target needs a matching qualification before batch writes",
                2,
            ),
            Value::Null,
        ));
    }
    let id = command.batch.as_deref().context("missing batch")?;
    let batch = match command.action {
        Action::Start if root.batch_exists(id)? => {
            let batch = root.batch(id, None)?;
            if batch.batch.scope != c.scope {
                return Ok((
                    diagnostic("batch scope differs from current profile", 2),
                    Value::Null,
                ));
            }
            return Ok((
                diagnostic("batch already exists; use resume", 3),
                summary(&batch)?.1,
            ));
        }
        Action::Start => root.batch(id, Some(&c.select(id).await?))?,
        Action::Resume => root.batch(id, None)?,
        _ => bail!("unexpected copy command"),
    };
    if batch.batch.scope != c.scope {
        return Ok((
            diagnostic("batch scope differs from current profile", 2),
            Value::Null,
        ));
    }
    let mut paths = HashSet::new();
    for (index, entry) in batch.batch.files.iter().enumerate() {
        ensure!(paths.insert(&entry.relative_path), "duplicate copy path");
        match &entry.key {
            Some(key) => ensure!(
                entry.reason.is_none() && c.target_key(&entry.relative_path)? == *key,
                "copy path binding differs"
            ),
            None => ensure!(entry.reason.is_some(), "invalid skipped file"),
        }
        batch.read(index)?;
    }
    for index in 0..batch.batch.files.len() {
        process_item(&root, &c, &batch, index).await?;
    }
    let (complete, result) = summary(&batch)?;
    Ok((if complete { 0 } else { 3 }, result))
}

pub fn run(args: impl Iterator<Item = String>) -> i32 {
    let mut args = args.peekable();
    if args
        .peek()
        .is_some_and(|first| first == "--help" || first == "-h")
    {
        println!("{USAGE}");
        return 0;
    }
    let Some(command) = Command::parse(args) else {
        return diagnostic(USAGE, 2);
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return diagnostic("unable to start protected copy runtime", 1),
    };
    match runtime.block_on(execute(command)) {
        Ok((code, value)) => {
            if !value.is_null() {
                println!("{value}");
            }
            code
        }
        Err(_) => diagnostic(
            "protected copy failed; check private state or storage connectivity",
            1,
        ),
    }
}

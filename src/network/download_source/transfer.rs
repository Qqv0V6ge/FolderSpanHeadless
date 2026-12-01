use super::{DownloadRepresentation, DownloadSourceClient, RangeSupport, RepresentationChanged};
use crate::runtime::downloads::{
    ConfirmedRange, DEFAULT_DOWNLOAD_CONNECTIONS, DownloadCheckpoint, DownloadProgress,
    DownloadSourceAttempt, DownloadStore,
};
use anyhow::{Result, ensure};
use futures_util::{
    StreamExt, TryStreamExt,
    stream::{self, FuturesUnordered},
};
use reqwest::{StatusCode, Url, header::HeaderMap};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    ops::RangeInclusive,
    path::{Path, PathBuf},
};
use tokio::{
    fs::{self, File},
    io::{AsyncReadExt, AsyncWriteExt},
};
use tokio_util::sync::CancellationToken;

const MAX_ACTIVE_TASKS: usize = 3;
const MIN_SEGMENT: u64 = 1024 * 1024;

impl DownloadSourceClient {
    pub(crate) async fn run_queue(
        &self,
        store: &DownloadStore,
        cancel: &CancellationToken,
        permits_source: impl Fn(&str) -> bool,
    ) {
        let mut active = HashSet::new();
        let mut workers = FuturesUnordered::new();
        let mut stalled = HashSet::new();
        while !cancel.is_cancelled() {
            for (owner, id) in store.queued_sources() {
                if workers.len() == MAX_ACTIVE_TASKS {
                    break;
                }
                if stalled.contains(&id) || !permits_source(&owner) || !active.insert(id.clone()) {
                    continue;
                }
                let attempt = match store.begin_download(&owner, &id) {
                    Ok(attempt) => attempt,
                    Err(_) => {
                        if store
                            .get(&owner, &id)
                            .is_some_and(|task| task.progress == DownloadProgress::Queued)
                        {
                            stalled.insert(id.clone());
                        }
                        active.remove(&id);
                        continue;
                    }
                };
                workers.push(async move {
                    let _ = self.download_stored(store, cancel, &attempt).await;
                    id
                });
            }
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = store.source_queue_changed.notified() => stalled.clear(),
                result = workers.next(), if !workers.is_empty() => {
                    if let Some(id) = result {
                        active.remove(&id);
                    }
                }
            }
        }
        // A worker can still be releasing its partial files and persisting its final checkpoint.
        while workers.next().await.is_some() {}
    }

    async fn download_stored(
        &self,
        store: &DownloadStore,
        cancel: &CancellationToken,
        attempt: &DownloadSourceAttempt<'_>,
    ) -> Result<()> {
        let (owner, id) = (attempt.owner.as_str(), attempt.id.as_str());
        let source = store.load_source(owner, id).and_then(|saved| {
            let source =
                saved.ok_or_else(|| anyhow::anyhow!("protected download source is unavailable"))?;
            let (url, headers) = source.request()?;
            Ok((url, headers, source.connections))
        });
        let (url, headers, connections) = match source {
            Ok(input) => input,
            Err(_) => {
                store.finish_source(owner, id, DownloadProgress::NeedsSource)?;
                anyhow::bail!("protected download source is unavailable");
            }
        };
        self.transfer(store, url, &headers, cancel, attempt, connections)
            .await
    }

    pub async fn download(
        &self,
        store: &DownloadStore,
        owner: &str,
        id: &str,
        url: Url,
        headers: &HeaderMap,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let attempt = store.begin_download(owner, id)?;
        self.transfer(
            store,
            url,
            headers,
            cancel,
            &attempt,
            DEFAULT_DOWNLOAD_CONNECTIONS,
        )
        .await
    }

    async fn transfer(
        &self,
        store: &DownloadStore,
        url: Url,
        headers: &HeaderMap,
        cancel: &CancellationToken,
        attempt: &DownloadSourceAttempt<'_>,
        connections: usize,
    ) -> Result<()> {
        let (owner, id) = (attempt.owner.as_str(), attempt.id.as_str());
        let result = tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(anyhow::anyhow!("download paused")),
            _ = attempt.cancel.cancelled() => Err(anyhow::anyhow!("download stopped")),
            result = self.download_payload(store, owner, id, url, headers, connections) => result,
        };
        let status = match &result {
            Ok((size, sha256)) => DownloadProgress::ReadyToDeliver {
                size: *size,
                sha256: *sha256,
            },
            Err(error) if error.is::<RepresentationChanged>() => DownloadProgress::NeedsRestart,
            Err(error)
                if error
                    .downcast_ref::<reqwest::Error>()
                    .and_then(reqwest::Error::status)
                    .is_some_and(|s| {
                        matches!(
                            s,
                            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::GONE
                        )
                    }) =>
            {
                DownloadProgress::NeedsSource
            }
            Err(_) => DownloadProgress::Paused,
        };
        let stage = store.existing_stage(owner, id);
        if let Some(directory) = &stage
            && result.is_err()
        {
            let confirmed = store.get(owner, id).and_then(|task| task.checkpoint);
            cleanup_parts(directory, confirmed.as_ref()).await;
        }
        store.finish_source(owner, id, status)?;
        if let Some(directory) = &stage
            && result.is_ok()
        {
            cleanup_parts(directory, None).await;
        }
        result.map(|_| ())
    }

    async fn download_payload(
        &self,
        store: &DownloadStore,
        owner: &str,
        id: &str,
        url: Url,
        headers: &HeaderMap,
        connections: usize,
    ) -> Result<(u64, [u8; 32])> {
        let directory = store.stage_directory(owner, id)?;
        let previous = store.get(owner, id).and_then(|task| task.checkpoint);
        if previous.is_none() {
            cleanup_parts(&directory, None).await;
        }
        let pending = directory.join("payload.part");
        let mut output = File::create(&pending).await?;
        let source = {
            let _permit = self.1.acquire().await?;
            self.probe(url.clone(), headers).await?
        };
        let (size, hash) = match source {
            RangeSupport::SingleStream => {
                ensure!(previous.is_none(), RepresentationChanged);
                let _permit = self.1.acquire().await?;
                let mut response = self
                    .get(url, headers, None, None)
                    .await?
                    .error_for_status()
                    .map_err(reqwest::Error::without_url)?;
                ensure!(
                    response.status() == StatusCode::OK,
                    "invalid download response"
                );
                let size = response
                    .content_length()
                    .ok_or_else(|| anyhow::anyhow!("download size unavailable"))?;
                let mut hash = Sha256::new();
                let mut written = 0;
                while let Some(bytes) = response
                    .chunk()
                    .await
                    .map_err(reqwest::Error::without_url)?
                {
                    ensure!(
                        bytes.len() as u64 <= size - written,
                        "download exceeded declared length"
                    );
                    output.write_all(&bytes).await?;
                    hash.update(&bytes);
                    written += bytes.len() as u64;
                }
                ensure!(written == size, "download ended early");
                (size, hash.finalize().into())
            }
            RangeSupport::Supported(representation) => {
                let mut checkpoint =
                    validate_checkpoint(&directory, &representation, previous).await?;
                let missing = missing_ranges(checkpoint.length, &checkpoint.ranges);
                let tasks = stream::iter(missing)
                    .map(|range| {
                        let url = url.clone();
                        let directory = &directory;
                        let representation = &representation;
                        async move {
                            let _permit = self.1.acquire().await?;
                            let first = *range.start();
                            let last = *range.end();
                            let path = part_path(directory, first, last);
                            let mut file = File::create(path).await?;
                            let sha256 = self
                                .write_range(url, headers, representation, range, &mut file)
                                .await?;
                            file.sync_all().await?;
                            Ok::<_, anyhow::Error>(ConfirmedRange {
                                first,
                                last,
                                sha256,
                            })
                        }
                    })
                    .buffer_unordered(connections);
                futures_util::pin_mut!(tasks);
                while let Some(part) = tasks.try_next().await? {
                    let index = checkpoint
                        .ranges
                        .partition_point(|old| old.first < part.first);
                    checkpoint.ranges.insert(index, part);
                    store.save_checkpoint(owner, id, checkpoint.clone())?;
                }
                let mut hash = Sha256::new();
                let mut size = 0u64;
                for part in &checkpoint.ranges {
                    let (length, part_hash) = read_part(
                        &part_path(&directory, part.first, part.last),
                        Some((&mut output, &mut hash)),
                    )
                    .await?;
                    ensure!(
                        length == part.last - part.first + 1 && part_hash == part.sha256,
                        "download part changed"
                    );
                    size += length;
                }
                ensure!(size == checkpoint.length, "download payload is incomplete");
                (size, hash.finalize().into())
            }
        };
        output.flush().await?;
        output.sync_all().await?;
        drop(output);
        let target = directory.join("payload.bin");
        // This name is private to this record and never a user destination.
        match fs::remove_file(&target).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        fs::rename(pending, target).await?;
        Ok((size, hash))
    }
}

async fn cleanup_parts(directory: &Path, checkpoint: Option<&DownloadCheckpoint>) {
    let Ok(mut entries) = fs::read_dir(directory).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name == "payload.part" {
            let _ = fs::remove_file(entry.path()).await;
            continue;
        }
        let Some((first, last)) = name
            .strip_prefix("range-")
            .and_then(|name| name.split_once('-'))
        else {
            continue;
        };
        let (Ok(first), Ok(last)) = (first.parse::<u64>(), last.parse::<u64>()) else {
            continue;
        };
        if !checkpoint.is_some_and(|saved| {
            saved
                .ranges
                .iter()
                .any(|part| part.first == first && part.last == last)
        }) {
            let _ = fs::remove_file(entry.path()).await;
        }
    }
}

async fn validate_checkpoint(
    directory: &Path,
    representation: &DownloadRepresentation,
    previous: Option<DownloadCheckpoint>,
) -> Result<DownloadCheckpoint> {
    let mut next = DownloadCheckpoint {
        resource_sha256: Sha256::digest(representation.resource.as_str()).into(),
        validator_sha256: Sha256::digest(representation.validator.as_bytes()).into(),
        length: representation.length,
        ranges: Vec::new(),
    };
    if let Some(previous) = previous {
        ensure!(
            previous.resource_sha256 == next.resource_sha256
                && previous.validator_sha256 == next.validator_sha256
                && previous.length == next.length,
            RepresentationChanged,
        );
        for part in previous.ranges {
            if read_part(&part_path(directory, part.first, part.last), None)
                .await
                .is_ok_and(|(size, hash)| size == part.last - part.first + 1 && hash == part.sha256)
            {
                next.ranges.push(part);
            }
        }
    }
    Ok(next)
}

fn missing_ranges(length: u64, confirmed: &[ConfirmedRange]) -> Vec<RangeInclusive<u64>> {
    let chunk = length
        .div_ceil((DEFAULT_DOWNLOAD_CONNECTIONS * 16) as u64)
        .max(MIN_SEGMENT);
    let mut result = Vec::new();
    let mut offset = 0;
    for end in confirmed
        .iter()
        .map(|part| (part.first, part.last + 1))
        .chain([(length, length)])
    {
        while offset < end.0 {
            let size = chunk.min(end.0 - offset);
            result.push(offset..=offset + size - 1);
            offset += size;
        }
        offset = end.1;
    }
    result
}

fn part_path(directory: &Path, first: u64, last: u64) -> PathBuf {
    directory.join(format!("range-{first}-{last}"))
}

async fn read_part(
    path: &Path,
    mut merge: Option<(&mut File, &mut Sha256)>,
) -> Result<(u64, [u8; 32])> {
    let mut file = File::open(path).await?;
    let mut data = vec![0u8; 64 * 1024];
    let mut hash = Sha256::new();
    let mut size = 0;
    loop {
        let read = file.read(&mut data).await?;
        if read == 0 {
            break;
        }
        let bytes = &data[..read];
        hash.update(bytes);
        size += read as u64;
        if let Some((output, combined_hash)) = &mut merge {
            output.write_all(bytes).await?;
            combined_hash.update(bytes);
        }
    }
    Ok((size, hash.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_gaps_on_both_sides_of_an_out_of_order_range() {
        let part = ConfirmedRange {
            first: MIN_SEGMENT,
            last: MIN_SEGMENT + 100,
            sha256: [0; 32],
        };
        assert_eq!(
            missing_ranges(2 * MIN_SEGMENT, &[part]),
            vec![0..=MIN_SEGMENT - 1, MIN_SEGMENT + 101..=2 * MIN_SEGMENT - 1]
        );
    }

    #[tokio::test]
    async fn restarted_execution_reuses_verified_parts_and_assembles_payload() -> Result<()> {
        use axum::{Router, body::Body, http::Response, routing::get};
        use std::{
            sync::{
                Arc, Mutex,
                atomic::{AtomicBool, Ordering},
            },
            time::Duration,
        };
        let fixture = Arc::new(
            (0..(2 * MIN_SEGMENT + 4))
                .map(|i| (i % 251) as u8)
                .collect::<Vec<u8>>(),
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let second_run = Arc::new(AtomicBool::new(false));
        let router = Router::new().route(
            "/file",
            get({
                let fixture = fixture.clone();
                let seen = seen.clone();
                let second_run = second_run.clone();
                move |headers: HeaderMap| {
                    let fixture = fixture.clone();
                    let seen = seen.clone();
                    let second_run = second_run.clone();
                    async move {
                        let (first, last) = headers
                            .get("range")
                            .unwrap()
                            .to_str()
                            .unwrap()
                            .strip_prefix("bytes=")
                            .unwrap()
                            .split_once('-')
                            .unwrap();
                        let first: usize = first.parse().unwrap();
                        let last: usize = last.parse().unwrap();
                        seen.lock().unwrap().push((first, last));
                        if first > 0 && !second_run.load(Ordering::SeqCst) {
                            std::future::pending::<()>().await;
                        }
                        Response::builder()
                            .status(206)
                            .header(
                                "content-range",
                                format!("bytes {first}-{last}/{}", fixture.len()),
                            )
                            .header("etag", "\"fixture\"")
                            .body(Body::from(fixture[first..=last].to_vec()))
                            .unwrap()
                    }
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let result = async {
            let root = tempfile::tempdir()?;
            let original = DownloadStore::load(root.path())?;
            let target = crate::downloads::DownloadTarget {
                endpoint: crate::downloads::DownloadEndpoint::Local,
                directory: root.path().to_string_lossy().into_owned(),
                file_name: "sample.bin".into(),
            };
            let task = original.admit("owner", "transfer", [0; 32], target, true)?;
            let source = Url::parse(&format!("http://fixture.test:{}/file", address.port()))?;
            let build_client = || -> Result<DownloadSourceClient> {
                Ok(DownloadSourceClient(
                    super::super::isolated_client()
                        .resolve("fixture.test", address)
                        .build()?,
                    tokio::sync::Semaphore::new(12),
                ))
            };
            let first = build_client()?;
            let cancellation = CancellationToken::new();
            let headers = HeaderMap::new();
            let (stopped, recorded) = tokio::join!(
                first.download(
                    &original,
                    "owner",
                    &task.id,
                    source.clone(),
                    &headers,
                    &cancellation
                ),
                async {
                    let status = tokio::time::timeout(Duration::from_secs(10), async {
                        loop {
                            if original
                                .get("owner", &task.id)
                                .unwrap()
                                .checkpoint
                                .is_some()
                            {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                    })
                    .await;
                    cancellation.cancel();
                    status
                },
            );
            recorded?;
            assert!(stopped.is_err());
            assert_eq!(
                original.get("owner", &task.id).unwrap().progress,
                DownloadProgress::Paused
            );
            let stage = root.path().join("downloads").join(&task.id);
            assert!(!stage.join("payload.part").exists());
            assert_eq!(std::fs::read_dir(&stage)?.count(), 1);
            drop(original);

            let recovered = DownloadStore::load(root.path())?;
            assert_eq!(
                recovered
                    .get("owner", &task.id)
                    .unwrap()
                    .checkpoint
                    .unwrap()
                    .ranges
                    .len(),
                1
            );
            recovered.queue_download("owner", &task.id)?;
            recovered.save_source(
                "owner",
                &task.id,
                crate::downloads::DownloadSourceInput {
                    url: source.to_string().into(),
                    cookie: Default::default(),
                    authorization: Default::default(),
                    user_agent: Default::default(),
                    connections: DEFAULT_DOWNLOAD_CONNECTIONS,
                    headers: Default::default(),
                },
            )?;
            let denied = recovered.admit("denied", "denied", [1; 32], task.target.clone(), true)?;
            let missing_source =
                recovered.admit("owner", "no-source", [2; 32], task.target.clone(), true)?;
            seen.lock().unwrap().clear();
            second_run.store(true, Ordering::SeqCst);
            let executor = build_client()?;
            let stop = CancellationToken::new();
            let (_, completed) = tokio::join!(
                executor.run_queue(&recovered, &stop, |owner| owner == "owner"),
                async {
                    let result = tokio::time::timeout(Duration::from_secs(10), async {
                        loop {
                            let state = recovered.get("owner", &task.id).unwrap().progress;
                            let other =
                                recovered.get("owner", &missing_source.id).unwrap().progress;
                            if matches!(state, DownloadProgress::ReadyToDeliver { .. })
                                && other == DownloadProgress::NeedsSource
                            {
                                break;
                            }
                            tokio::time::sleep(Duration::from_millis(5)).await;
                        }
                    })
                    .await;
                    stop.cancel();
                    result
                },
            );
            completed?;
            assert_eq!(
                recovered.get("denied", &denied.id).unwrap().progress,
                DownloadProgress::Queued
            );
            let hash: [u8; 32] = Sha256::digest(fixture.as_slice()).into();
            let state = recovered.get("owner", &task.id).unwrap().progress;
            assert_eq!(
                state,
                DownloadProgress::ReadyToDeliver {
                    size: fixture.len() as u64,
                    sha256: hash
                }
            );
            assert_eq!(
                fs::read(
                    root.path()
                        .join("downloads")
                        .join(&task.id)
                        .join("payload.bin")
                )
                .await?,
                *fixture
            );
            assert_eq!(std::fs::read_dir(&stage)?.count(), 1);
            let mut ranges = seen.lock().unwrap().clone();
            ranges.sort();
            assert_eq!(
                ranges,
                [
                    (0, 0),
                    (MIN_SEGMENT as usize, 2 * MIN_SEGMENT as usize - 1),
                    (2 * MIN_SEGMENT as usize, fixture.len() - 1)
                ]
            );
            Ok::<_, anyhow::Error>(())
        }
        .await;
        server.abort();
        result
    }
}

use super::{
    ConflictMode, DestinationIssue, DownloadEndpoint, DownloadProgress, DownloadStore,
    DownloadTask, owned_task, sibling_names,
};
use crate::{
    management::{reply::ResourceUnavailable, session::Session},
    network::peer::download::{DevicePublicationState, DownloadDevice, DownloadFile},
    runtime::{
        access::{Credentials, Feature},
        config::random_id,
    },
    storage::remote::{
        DownloadNetwork,
        content::{DownloadContentBinding, DownloadContentOutcome, EncryptedDownloadReceipt},
        webdav::{DownloadProperties, WebDav},
    },
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    sync::{Arc, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[cfg(feature = "pro")]
#[rustfmt::skip]
#[path = "../../../pro/src/storage/remote/cloud/download_delivery.rs"]
mod cloud_delivery;
#[cfg(feature = "pro")]
use crate::storage::remote::cloud::CloudDownloadTarget;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct RemotePublication {
    pub(super) id: String,
    pub(super) validator: String,
    stable_identity: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    encrypted: Option<EncryptedDownloadReceipt>,
    #[serde(default)]
    pub(super) commit_started: bool,
}

impl RemotePublication {
    fn new() -> Self {
        Self {
            id: random_id(16),
            validator: String::new(),
            stable_identity: String::new(),
            encrypted: None,
            commit_started: false,
        }
    }
}

pub(super) struct Binding {
    session: Weak<Session>,
    destination: RemoteDestination,
}

pub(crate) enum RemoteDestination {
    WebDav(DownloadNetwork),
    #[cfg(feature = "pro")]
    Cloud(DownloadNetwork, CloudDownloadTarget),
    Device(DownloadDevice),
    Encrypted(DownloadContentBinding),
}

impl RemoteDestination {
    fn feature(&self) -> Feature {
        match self {
            Self::WebDav(_) | Self::Encrypted(_) => Feature::Storage,
            #[cfg(feature = "pro")]
            Self::Cloud(_, _) => Feature::Storage,
            Self::Device(_) => Feature::Devices,
        }
    }

    fn endpoint_matches(&self, endpoint: &DownloadEndpoint) -> bool {
        #[cfg(feature = "pro")]
        if matches!(self, Self::Cloud(_, _)) {
            return matches!(endpoint, DownloadEndpoint::Network { .. });
        }
        matches!(
            (self, endpoint),
            (Self::Device(_), DownloadEndpoint::Device { .. })
                | (
                    Self::WebDav(_) | Self::Encrypted(_),
                    DownloadEndpoint::Network { .. }
                )
        )
    }

    fn closed(&self) -> &CancellationToken {
        match self {
            Self::WebDav(network) => network.closed(),
            #[cfg(feature = "pro")]
            Self::Cloud(network, _) => network.closed(),
            Self::Device(device) => device.closed(),
            Self::Encrypted(location) => location.closed(),
        }
    }

    pub(crate) async fn available_name(
        &self,
        directory: &str,
        names: impl Iterator<Item = String>,
    ) -> Result<String> {
        #[cfg(feature = "pro")]
        if let Self::Cloud(_, location) = self {
            let existing = location.names().await?;
            return names
                .into_iter()
                .find(|name| !location.name_taken(&existing, name))
                .ok_or(ResourceUnavailable("no available download destination name").into());
        }
        if let Self::Encrypted(location) = self {
            let existing = location.directory_names().await?;
            return names
                .into_iter()
                .find(|name| !existing.contains(name))
                .ok_or(ResourceUnavailable("no available download destination name").into());
        }
        for name in names {
            let exists = match self {
                Self::WebDav(network) => network
                    .client()
                    .download_publication_probe(&file_path(directory, &name))
                    .await?
                    .is_some(),
                Self::Device(device) => device.exists(&name).await?,
                Self::Encrypted(_) => unreachable!(),
                #[cfg(feature = "pro")]
                Self::Cloud(_, _) => unreachable!(),
            };
            if !exists {
                return Ok(name);
            }
        }
        Err(ResourceUnavailable("no available download destination name").into())
    }
}

fn permitted(credentials: &Credentials, owner: &str, feature: Feature) -> bool {
    credentials.keys().iter().any(|key| {
        key.id == owner && key.access.allows(Feature::OutboundHttp) && key.access.allows(feature)
    })
}

fn file_path(directory: &str, name: &str) -> String {
    format!("{}/{}", directory.trim_end_matches('/'), name)
}

fn verified_source(task: &DownloadTask) -> Option<(u64, [u8; 32])> {
    match task.progress {
        DownloadProgress::ReadyToDeliver { size, sha256 }
        | DownloadProgress::NeedsDestination { size, sha256 }
        | DownloadProgress::NeedsVerification { size, sha256, .. } => Some((size, sha256)),
        _ => None,
    }
}

impl DownloadStore {
    pub(crate) async fn check_network_binding(
        session: &Session,
        handle: &str,
        directory: &str,
        directory_id: Option<&str>,
    ) -> Result<(RemoteDestination, String)> {
        session.access.require(Feature::Storage)?;
        let network = DownloadNetwork::bind(session, handle)?;
        let closed = network.closed().clone();
        tokio::select! {
            biased;
            _ = session.cancel.cancelled() => Err(ResourceUnavailable("download destination session closed").into()),
            _ = closed.cancelled() => Err(ResourceUnavailable("download network connection closed").into()),
            target = async {
                #[cfg(feature = "pro")]
                if let Some(cloud) = network.cloud() {
                    let target = CloudDownloadTarget::bind(cloud, directory, directory_id).await?;
                    let identity = target.identity().to_owned();
                    return Ok((RemoteDestination::Cloud(network, target), identity));
                }
                ensure!(directory_id.is_none(), "unexpected download directory identity");
                let identity = network.target_identity(directory).await?;
                Ok((RemoteDestination::WebDav(network), identity))
            } => target,
        }
    }

    pub(crate) fn bind_remote_destination(
        &self,
        owner: &str,
        id: &str,
        session: &Arc<Session>,
        destination: RemoteDestination,
        identity: &str,
        name: Option<String>,
    ) -> Result<()> {
        ensure!(
            !session.expired() && !destination.closed().is_cancelled(),
            ResourceUnavailable("download destination session closed")
        );
        let mut bindings = self
            .network_deliveries
            .lock()
            .expect("download network bindings lock");
        self.update(owner, id, |task| {
            ensure!(
                destination.endpoint_matches(&task.target.endpoint)
                    && task.remote_directory.as_deref() == Some(identity),
                ResourceUnavailable("download network destination changed")
            );
            ensure!(
                !matches!(
                    task.progress,
                    DownloadProgress::Publishing { .. }
                        | DownloadProgress::Completed
                        | DownloadProgress::Cancelled
                ),
                ResourceUnavailable("download destination cannot be changed")
            );
            ensure!(
                task.destination_issue != Some(DestinationIssue::NameConflict) || name.is_some(),
                "download name conflict requires a choice"
            );
            if let Some(name) = name {
                ensure!(
                    matches!(task.progress, DownloadProgress::NeedsDestination { .. })
                        && task.destination_issue == Some(DestinationIssue::NameConflict),
                    ResourceUnavailable("download destination name is already bound")
                );
                task.local_name = Some(name);
                task.destination().validate()?;
            }
            if let DownloadProgress::NeedsDestination { size, sha256 } = task.progress {
                task.progress = DownloadProgress::ReadyToDeliver { size, sha256 };
            }
            task.destination_issue = None;
            Ok(())
        })?;
        bindings.insert(
            id.to_owned(),
            Binding {
                session: Arc::downgrade(session),
                destination,
            },
        );
        self.network_delivery_changed.notify_one();
        Ok(())
    }

    pub(crate) async fn run_remote_deliveries(
        &self,
        credentials: &Credentials,
        cancel: &CancellationToken,
    ) {
        loop {
            let pending = {
                let state = self.state.lock().expect("download state lock");
                state
                    .tasks
                    .values()
                    .filter(|task| {
                        task.remote_directory.is_some()
                            && !state.active_sources.contains_key(&task.id)
                            && matches!(
                                task.progress,
                                DownloadProgress::ReadyToDeliver { .. }
                                    | DownloadProgress::NeedsVerification { .. }
                            )
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            };
            for task in pending {
                if cancel.is_cancelled() {
                    return;
                }
                let binding = {
                    let mut bindings = self
                        .network_deliveries
                        .lock()
                        .expect("download network bindings lock");
                    let binding = bindings.remove(&task.id).and_then(|binding| {
                        let session = binding.session.upgrade()?;
                        Some((binding, session))
                    });
                    if binding.is_none()
                        && matches!(task.progress, DownloadProgress::ReadyToDeliver { .. })
                    {
                        let _ =
                            self.mark_remote_waiting(&task, DestinationIssue::Unavailable, false);
                    }
                    binding
                };
                let Some((binding, session)) = binding else {
                    continue;
                };
                let authorizing = async {
                    while permitted(credentials, &task.owner, binding.destination.feature())
                        && !session.expired()
                    {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                    }
                };
                let _ = tokio::select! {
                    biased;
                    _ = cancel.cancelled() => Err(ResourceUnavailable("runtime stopping").into()),
                    _ = session.cancel.cancelled() => Err(ResourceUnavailable("download destination session closed").into()),
                    _ = binding.destination.closed().cancelled() => Err(ResourceUnavailable("download destination connection closed").into()),
                    _ = authorizing => Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into()),
                    result = self.deliver_remote(&task, &binding.destination) => result,
                }.inspect_err(|_| {
                    let _ = self.mark_remote_waiting(&task, DestinationIssue::Unavailable, true);
                });
            }
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = self.network_delivery_changed.notified() => {},
                _ = tokio::time::sleep(Duration::from_secs(1)) => self.network_deliveries
                    .lock().expect("download network bindings lock")
                    .retain(|_, binding| !binding.destination.closed().is_cancelled()
                        && binding.session.upgrade().is_some_and(|session| !session.expired())),
            }
        }
    }

    fn mark_remote_waiting(
        &self,
        task: &DownloadTask,
        issue: DestinationIssue,
        uncertain: bool,
    ) -> Result<()> {
        let (size, sha256) = verified_source(task).context("download payload is not ready")?;
        self.update(&task.owner, &task.id, |current| {
            if current.progress == DownloadProgress::Cancelled {
                return Ok(());
            }
            current.progress = match &current.progress {
                DownloadProgress::ReadyToDeliver { .. } => {
                    DownloadProgress::NeedsDestination { size, sha256 }
                }
                DownloadProgress::Publishing { publication_id, .. }
                    if uncertain
                        && current
                            .remote_publication
                            .as_ref()
                            .is_some_and(|receipt| receipt.commit_started) =>
                {
                    DownloadProgress::NeedsVerification {
                        publication_id: publication_id.clone(),
                        size,
                        sha256,
                    }
                }
                DownloadProgress::Publishing { .. } => {
                    DownloadProgress::NeedsDestination { size, sha256 }
                }
                DownloadProgress::NeedsVerification { .. } => return Ok(()),
                _ => return Ok(()),
            };
            current.destination_issue = Some(issue);
            Ok(())
        })
    }

    async fn deliver_remote(&self, task: &DownloadTask, binding: &RemoteDestination) -> Result<()> {
        let mut task = task.clone();
        if task.conflict_mode == ConflictMode::KeepBoth
            && matches!(task.progress, DownloadProgress::ReadyToDeliver { .. })
            && task.remote_publication.is_none()
        {
            let destination = task.destination();
            let chosen = binding
                .available_name(
                    &destination.directory,
                    std::iter::once(destination.file_name.clone())
                        .chain(sibling_names(&destination.file_name)),
                )
                .await?;
            if chosen != destination.file_name {
                self.update(&task.owner, &task.id, |current| {
                    ensure!(
                        current.progress == task.progress && current.destination() == destination
                    );
                    current.local_name = Some(chosen.clone());
                    current.destination().validate()
                })?;
                task.local_name = Some(chosen);
            }
        }
        match binding {
            RemoteDestination::WebDav(network) => self.deliver_network(&task, network).await,
            #[cfg(feature = "pro")]
            RemoteDestination::Cloud(_, target) => self.deliver_cloud(&task, target).await,
            RemoteDestination::Device(device) => self.deliver_device(&task, device).await,
            RemoteDestination::Encrypted(location) => self.deliver_encrypted(&task, location).await,
        }
    }

    async fn deliver_network(&self, task: &DownloadTask, network: &DownloadNetwork) -> Result<()> {
        let (size, sha256) = verified_source(task).context("download payload is not ready")?;
        let destination = task.destination();
        let verify_only = matches!(task.progress, DownloadProgress::NeedsVerification { .. });
        let mut publication = task
            .remote_publication
            .clone()
            .unwrap_or_else(RemotePublication::new);
        let stage = file_path(
            &destination.directory,
            &format!(".folderspan-download-{}.part", publication.id),
        );
        let final_path = file_path(&destination.directory, &destination.file_name);
        let webdav = network.client();
        let current_identity = network.target_identity(&destination.directory).await?;
        ensure!(
            task.remote_directory.as_deref() == Some(&current_identity),
            ResourceUnavailable("download network destination changed")
        );
        let final_entry = webdav.download_publication_probe(&final_path).await?;
        if !verify_only && final_entry.is_some() {
            return self.mark_remote_waiting(task, DestinationIssue::NameConflict, false);
        }
        let found = webdav.download_publication_probe(&stage).await?;
        if verify_only {
            if let Some(entry) = final_entry {
                if !publication.stable_identity.is_empty()
                    && entry.resource_id == publication.stable_identity
                    && verified_entry(webdav, &final_path, &entry, size, sha256).await?
                {
                    return self.complete_network(task);
                }
                if found
                    .as_ref()
                    .is_some_and(|entry| stage_belongs_to(entry, &publication, size))
                {
                    return self.update(&task.owner, &task.id, |current| {
                        ensure!(current.progress == task.progress);
                        current.progress = DownloadProgress::NeedsDestination { size, sha256 };
                        current.destination_issue = Some(DestinationIssue::NameConflict);
                        Ok(())
                    });
                }
                return Err(ResourceUnavailable("download publication is uncertain").into());
            }
            if !found
                .as_ref()
                .is_some_and(|entry| stage_belongs_to(entry, &publication, size))
            {
                return Err(ResourceUnavailable("download publication is uncertain").into());
            }
        }
        self.begin_remote_publication(task, &publication, size, sha256)?;
        let prepared = if let Some(entry) = found {
            entry
        } else {
            if let Err(error) = webdav
                .download_upload_stage(&stage, &self.task_stage(&task.id).join("payload.bin"), size)
                .await
            {
                self.mark_remote_waiting(task, DestinationIssue::Unavailable, false)?;
                return Err(error);
            }
            webdav
                .download_publication_probe(&stage)
                .await?
                .context("download stage is not visible")?
        };
        if !stage_belongs_to(&prepared, &publication, size)
            || !verified_entry(webdav, &stage, &prepared, size, sha256).await?
        {
            self.mark_remote_waiting(task, DestinationIssue::Unavailable, false)?;
            return Err(ResourceUnavailable("download staging could not be verified").into());
        }
        publication.validator = prepared
            .strong_validator()
            .context("download stage has no strong validator")?
            .to_owned();
        publication.stable_identity = prepared.resource_id;
        ensure!(
            task.remote_directory.as_deref()
                == Some(&network.target_identity(&destination.directory).await?),
            ResourceUnavailable("download network destination changed")
        );
        self.begin_remote_commit(task, &mut publication)?;
        if !webdav
            .download_publish_stage(&stage, &final_path, &publication.validator)
            .await?
        {
            return self.mark_remote_waiting(task, DestinationIssue::NameConflict, false);
        }
        let final_entry = webdav
            .download_publication_probe(&final_path)
            .await?
            .context("download publication is not visible")?;
        ensure!(
            (publication.stable_identity.is_empty()
                || final_entry.resource_id == publication.stable_identity)
                && verified_entry(webdav, &final_path, &final_entry, size, sha256).await?,
            ResourceUnavailable("download publication is uncertain")
        );
        self.complete_network(task)
    }

    fn begin_remote_publication(
        &self,
        task: &DownloadTask,
        publication: &RemotePublication,
        size: u64,
        sha256: [u8; 32],
    ) -> Result<()> {
        self.edit_state(|state| {
            ensure!(!state.active_sources.contains_key(&task.id));
            let current = owned_task(state, &task.owner, &task.id)?;
            ensure!(
                current.progress == task.progress && current.destination() == task.destination()
            );
            current.remote_publication = Some(publication.clone());
            current.progress = DownloadProgress::Publishing {
                publication_id: publication.id.clone(),
                size,
                sha256,
            };
            current.destination_issue = None;
            Ok(())
        })
    }

    fn begin_remote_commit(
        &self,
        task: &DownloadTask,
        publication: &mut RemotePublication,
    ) -> Result<()> {
        publication.commit_started = true;
        self.update(&task.owner, &task.id, |current| {
            ensure!(matches!(&current.progress, DownloadProgress::Publishing { publication_id, .. } if publication_id == &publication.id));
            current.remote_publication = Some(publication.clone());
            Ok(())
        })
    }

    async fn deliver_device(&self, task: &DownloadTask, device: &DownloadDevice) -> Result<()> {
        let (size, sha256) = verified_source(task).context("download payload is not ready")?;
        let destination = task.destination();
        let verify_only = matches!(task.progress, DownloadProgress::NeedsVerification { .. });
        let mut publication = task
            .remote_publication
            .clone()
            .unwrap_or_else(RemotePublication::new);
        if publication.stable_identity.is_empty() && !verify_only {
            publication = RemotePublication::new();
        }
        let stage = format!(".folderspan-download-{}.part", publication.id);
        let file = DownloadFile {
            temporary_name: &stage,
            final_name: &destination.file_name,
            size,
            sha256,
        };
        device.check_directory().await?;
        if !publication.stable_identity.is_empty() {
            match device.verify(&file, &publication.stable_identity).await? {
                DevicePublicationState::Published => {
                    if !verify_only {
                        self.begin_remote_publication(task, &publication, size, sha256)?;
                    }
                    return self.complete_network(task);
                }
                DevicePublicationState::Staged => {}
                DevicePublicationState::Uncertain => {
                    return Err(ResourceUnavailable("device publication is uncertain").into());
                }
            }
        }
        if device.exists(&destination.file_name).await? {
            if verify_only {
                return self.update(&task.owner, &task.id, |current| {
                    ensure!(current.progress == task.progress);
                    current.progress = DownloadProgress::NeedsDestination { size, sha256 };
                    current.destination_issue = Some(DestinationIssue::NameConflict);
                    Ok(())
                });
            }
            return self.mark_remote_waiting(task, DestinationIssue::NameConflict, false);
        }
        self.begin_remote_publication(task, &publication, size, sha256)?;
        if publication.stable_identity.is_empty() {
            publication.stable_identity = device
                .stage(&file, &self.task_stage(&task.id).join("payload.bin"))
                .await?;
        }
        device.check_directory().await?;
        self.begin_remote_commit(task, &mut publication)?;
        if !device.publish(&file, &publication.stable_identity).await? {
            return self.mark_remote_waiting(task, DestinationIssue::NameConflict, false);
        }
        ensure!(
            device.verify(&file, &publication.stable_identity).await?
                == DevicePublicationState::Published,
            ResourceUnavailable("device publication is uncertain")
        );
        self.complete_network(task)
    }

    async fn deliver_encrypted(
        &self,
        task: &DownloadTask,
        location: &DownloadContentBinding,
    ) -> Result<()> {
        let (size, sha256) = verified_source(task).context("download payload is not ready")?;
        let destination = task.destination();
        let mut publication = task
            .remote_publication
            .clone()
            .filter(|publication| publication.encrypted.is_some())
            .unwrap_or_else(RemotePublication::new);
        let folder = self.task_stage(&task.id);
        let ciphertext = folder.join(format!("encrypted-{}.bin", publication.id));
        self.begin_remote_publication(task, &publication, size, sha256)?;
        if publication.encrypted.is_none() {
            match location
                .prepare(
                    &destination.file_name,
                    &folder.join("payload.bin"),
                    &ciphertext,
                    size,
                    sha256,
                )
                .await
            {
                Ok(receipt) => publication.encrypted = Some(receipt),
                Err(error)
                    if error
                        .downcast_ref::<crate::storage::content_crypto::ContentError>()
                        .is_some_and(|error| {
                            error.0 == crate::storage::content_crypto::ErrorCode::Conflict
                        }) =>
                {
                    return self.mark_remote_waiting(task, DestinationIssue::NameConflict, false);
                }
                Err(error) => return Err(error),
            }
        }
        self.begin_remote_commit(task, &mut publication)?;
        let receipt = publication
            .encrypted
            .as_ref()
            .context("missing encrypted publication receipt")?;
        match location
            .publish(&destination.file_name, &ciphertext, receipt)
            .await?
        {
            DownloadContentOutcome::Completed => self.complete_network(task),
            DownloadContentOutcome::NameConflict => {
                self.update(&task.owner, &task.id, |current| {
                    current.remote_publication = None;
                    Ok(())
                })?;
                let _ = tokio::fs::remove_file(&ciphertext).await;
                self.mark_remote_waiting(task, DestinationIssue::NameConflict, false)
            }
            DownloadContentOutcome::NeedsVerification => {
                Err(ResourceUnavailable("encrypted publication is uncertain").into())
            }
        }
    }

    fn complete_network(&self, task: &DownloadTask) -> Result<()> {
        self.update(&task.owner, &task.id, |current| {
            ensure!(matches!(
                current.progress,
                DownloadProgress::Publishing { .. } | DownloadProgress::NeedsVerification { .. }
            ));
            current.progress = DownloadProgress::Completed;
            current.remote_publication = None;
            current.destination_issue = None;
            Ok(())
        })?;
        self.remove_task_stage(&task.id)
    }
}

async fn verified_entry(
    webdav: &WebDav,
    path: &str,
    entry: &DownloadProperties,
    size: u64,
    sha256: [u8; 32],
) -> Result<bool> {
    let Some(validator) = entry.strong_validator() else {
        return Ok(false);
    };
    if entry.collection
        || entry.length != Some(size)
        || !webdav
            .download_matches(path, validator, size, sha256)
            .await?
    {
        return Ok(false);
    }
    Ok(webdav
        .download_publication_probe(path)
        .await?
        .is_some_and(|after| {
            !after.collection
                && after.length == Some(size)
                && after.resource_id == entry.resource_id
                && after.strong_validator() == Some(validator)
        }))
}

fn stage_belongs_to(
    entry: &DownloadProperties,
    publication: &RemotePublication,
    size: u64,
) -> bool {
    !entry.collection
        && entry.length == Some(size)
        && entry.strong_validator().is_some_and(|validator| {
            publication.validator.is_empty() || validator == publication.validator
        })
        && (publication.stable_identity.is_empty()
            || entry.resource_id == publication.stable_identity)
}

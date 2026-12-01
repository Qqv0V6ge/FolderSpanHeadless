use super::super::webdav::WebDav;
use super::{
    Client, Config, Handle, Location, Path, authorization_owner, child_path, location,
    logical::{Logical, PreparedFile},
    new_uuid,
    operations::hash_file,
    owner, readonly, scope, stages, validate_reference,
    vault::Vault,
};
use crate::{
    management::{
        reply::{PlatformFailure, ResourceUnavailable},
        session::Session,
    },
    runtime::access::Feature,
    storage::{
        accounts::Storage,
        content_crypto::{self, ContentError, ErrorCode},
        content_history::{Commit, Kind, object_scope},
    },
};
use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    io::Read,
    path::{Path as FilePath, PathBuf},
    sync::{Arc, Weak},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DownloadContentAccess {
    handle: String,
    config: Config,
    directory_reference: Option<Value>,
}

pub(crate) struct DownloadContentBinding {
    session: Weak<Session>,
    unlock: Arc<Handle>,
    grant: CancellationToken,
    store: Arc<Storage>,
    config: Config,
    location: Location,
    directory: Path,
    scope: String,
    identity: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct EncryptedDownloadReceipt {
    directory_identity: String,
    record: Commit,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum DownloadContentOutcome {
    Completed,
    NameConflict,
    NeedsVerification,
}

struct Authorized {
    client: Client,
    owner: String,
    key: Zeroizing<[u8; 32]>,
}

impl Authorized {
    fn webdav(&self) -> &WebDav {
        let Client::WebDav(webdav) = &self.client else {
            unreachable!("encrypted download bindings check WebDAV at admission");
        };
        webdav
    }
}

impl DownloadContentBinding {
    pub(crate) async fn bind(
        session: &Arc<Session>,
        store: &Arc<Storage>,
        access: DownloadContentAccess,
        directory: &str,
    ) -> Result<(Self, String)> {
        session.access.require(Feature::OutboundHttp)?;
        session.access.require(Feature::Storage)?;
        ensure!(
            access.config.protocol == "WebDav"
                && matches!(access.config.separator.as_str(), "" | "/")
                && !readonly(&access.config),
            ResourceUnavailable("connection does not support encrypted download publication")
        );
        crate::storage::remote::validate_write_path(directory)?;
        ensure!(
            directory.starts_with('/')
                && directory.trim() == directory
                && !directory.contains('\\'),
            ResourceUnavailable("invalid download directory")
        );
        validate_reference(access.directory_reference.as_ref())?;
        let unlock = session
            .resource::<Handle>(&access.handle)
            .map_err(|_| ResourceUnavailable("download password context is unavailable"))?;
        let location = location(&access.config)?
            .filter(|location| location.enabled)
            .ok_or(ResourceUnavailable("password protection is not enabled"))?;
        let scope = scope(&access.config)?;
        let authorization = authorization_owner(&access.config, &location.root)?;
        unlock
            .keys
            .key(&scope, &owner(store, &access.config, &location.root)?)?;
        let grant = unlock
            .download_grants
            .lock()
            .unwrap()
            .entry((scope.clone(), authorization))
            .or_insert_with(|| unlock.cancel.child_token())
            .clone();
        let directory = Path {
            path: if directory == "/" {
                "/".into()
            } else {
                directory.trim_end_matches('/').into()
            },
            reference: access.directory_reference,
        };
        let mut binding = Self {
            session: Arc::downgrade(session),
            unlock,
            grant,
            store: store.clone(),
            config: access.config,
            location,
            directory,
            scope,
            identity: String::new(),
        };
        let authorized = binding.authorized()?;
        let cancel = binding.grant.child_token();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let vault = binding.vault(&authorized, &cancel)?;
        let logical = Logical::new(
            &authorized.client,
            &binding.location,
            &vault,
            &authorized.key,
        );
        let identity = binding
            .while_authorized(binding.directory_identity(&authorized, &logical))
            .await?;
        binding.identity.clone_from(&identity);
        Ok((binding, identity))
    }

    pub(crate) fn closed(&self) -> &CancellationToken {
        &self.grant
    }

    fn session(&self) -> Result<Arc<Session>> {
        self.session
            .upgrade()
            .filter(|session| !session.expired() && !self.grant.is_cancelled())
            .ok_or(ResourceUnavailable("download password context is closed").into())
    }

    fn current_owner(&self) -> Result<String> {
        owner(&self.store, &self.config, &self.location.root)
    }

    fn authorized(&self) -> Result<Authorized> {
        let session = self.session()?;
        let owner = self.current_owner()?;
        let key = self.unlock.keys.key(&self.scope, &owner)?;
        let client = Client::create(&self.config, Some(&self.store), &session, "")?;
        ensure!(
            client.writable(),
            ContentError(ErrorCode::ReadOnly, "this location is read-only")
        );
        let Client::WebDav(webdav) = client else {
            return Err(ResourceUnavailable(
                "connection does not support encrypted download publication",
            )
            .into());
        };
        Ok(Authorized {
            client: Client::WebDav(webdav.download_transfer()?),
            owner,
            key,
        })
    }

    async fn while_authorized<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        let session = self.session()?;
        let owner = self.current_owner()?;
        let monitor = async {
            loop {
                ensure!(
                    !session.expired() && self.current_owner()? == owner,
                    ResourceUnavailable("download destination authorization changed")
                );
                self.unlock.keys.key(&self.scope, &owner)?;
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::select! {
            biased;
            _ = session.cancel.cancelled() => Err(ResourceUnavailable("download session closed").into()),
            _ = self.grant.cancelled() => Err(ResourceUnavailable("download password context is closed").into()),
            result = monitor => result,
            result = work => result,
        }
    }

    fn vault<'a>(
        &'a self,
        authorized: &'a Authorized,
        cancel: &'a CancellationToken,
    ) -> Result<Vault<'a>> {
        Vault::new(
            &authorized.client,
            &self.location.root,
            &self.store,
            &authorized.owner,
            cancel,
        )
    }

    async fn directory_identity(
        &self,
        authorized: &Authorized,
        logical: &Logical<'_>,
    ) -> Result<String> {
        let (logical_id, physical) = logical.download_directory(&self.directory).await?;
        let dav = authorized.webdav();
        let root = dav
            .download_directory_identity(&self.location.root.path)
            .await?;
        let entry = match physical {
            Some(path) => dav.download_directory_identity(&path.path).await?,
            None => logical_id.context("download directory identity is unavailable")?,
        };
        let account = authorization_owner(&self.config, &self.location.root)?;
        Ok(hex::encode(Sha256::digest(serde_json::to_vec(&(
            account,
            &self.location.vault_id,
            &self.directory.path,
            root,
            entry,
        ))?)))
    }

    async fn require_directory(
        &self,
        authorized: &Authorized,
        logical: &Logical<'_>,
    ) -> Result<()> {
        ensure!(
            self.identity == self.directory_identity(authorized, logical).await?,
            ResourceUnavailable("download encrypted directory changed")
        );
        Ok(())
    }

    fn target(&self, file_name: &str) -> Result<Path> {
        ensure!(
            crate::storage::remote::safe_segment(file_name)
                && !file_name.chars().any(char::is_control)
                && !matches!(file_name, ".folderspan-vault" | ".folderspan-content.json"),
            ResourceUnavailable("invalid encrypted download filename")
        );
        child_path(&self.directory, file_name)
    }

    pub(crate) async fn directory_names(&self) -> Result<Vec<String>> {
        let authorized = self.authorized()?;
        let cancel = self.grant.child_token();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let vault = self.vault(&authorized, &cancel)?;
        let logical = Logical::new(&authorized.client, &self.location, &vault, &authorized.key);
        self.while_authorized(async {
            self.require_directory(&authorized, &logical).await?;
            Ok(logical
                .list(&self.directory)
                .await?
                .into_iter()
                .map(|entry| entry.name)
                .collect())
        })
        .await
    }

    pub(crate) async fn prepare(
        &self,
        file_name: &str,
        source_path: &FilePath,
        encrypted_path: &FilePath,
        size: u64,
        sha256: [u8; 32],
    ) -> Result<EncryptedDownloadReceipt> {
        let authorized = self.authorized()?;
        let cancel = self.grant.child_token();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let vault = self.vault(&authorized, &cancel)?;
        let logical = Logical::new(&authorized.client, &self.location, &vault, &authorized.key);
        let target = self.target(file_name)?;
        self.while_authorized(async {
            self.require_directory(&authorized, &logical).await?;
            ensure!(
                logical.stat(&target).await?.is_none(),
                ContentError(ErrorCode::Conflict, "download filename already exists")
            );
            let object_id = new_uuid()?;
            let operation_id = new_uuid()?;
            let (length, digest) = encrypt_stage(
                source_path.into(),
                encrypted_path.into(),
                size,
                sha256,
                authorized.key.clone(),
                object_scope(&self.location.vault_id, &object_id)?,
                cancel.clone(),
            )
            .await?;
            self.require_directory(&authorized, &logical).await?;
            let record = logical
                .prepare_file(
                    &target,
                    PreparedFile {
                        object_id: &object_id,
                        operation_id: &operation_id,
                        ciphertext_length: length,
                        ciphertext_digest: &digest,
                        size: i64::try_from(size)?,
                        updated_date: crate::storage::accounts::now(),
                    },
                )
                .await?;
            ensure!(
                record.parents.is_empty(),
                ContentError(ErrorCode::Conflict, "download filename already exists")
            );
            self.require_directory(&authorized, &logical).await?;
            Ok(EncryptedDownloadReceipt {
                directory_identity: self.identity.clone(),
                record,
            })
        })
        .await
    }

    pub(crate) async fn publish(
        &self,
        file_name: &str,
        encrypted_path: &FilePath,
        receipt: &EncryptedDownloadReceipt,
    ) -> Result<DownloadContentOutcome> {
        let authorized = self.authorized()?;
        let cancel = self.grant.child_token();
        let _cancel_on_drop = cancel.clone().drop_guard();
        let vault = self.vault(&authorized, &cancel)?;
        let logical = Logical::new(&authorized.client, &self.location, &vault, &authorized.key);
        let target = self.target(file_name)?;
        let record = &receipt.record;
        record.validate()?;
        ensure!(
            receipt.directory_identity == self.identity
                && record.vault_id == self.location.vault_id
                && record.name == file_name
                && record.kind == Kind::File
                && record.parents.is_empty(),
            ResourceUnavailable("encrypted download publication target changed")
        );
        self.while_authorized(async {
            self.require_directory(&authorized, &logical).await?;
            let history = vault
                .history(&record.vault_id, &authorized.key, false)
                .await?;
            if let Some(prior) = history.records().get(&record.operation_id) {
                ensure!(
                    prior == record,
                    ResourceUnavailable("encrypted download publication changed")
                );
                let still_visible = history.head(&record.entry_id)? == Some(record)
                    && logical
                        .stat(&target)
                        .await?
                        .as_ref()
                        .and_then(|entry| entry.reference.as_ref())
                        .and_then(|reference| reference.get("content"))
                        .and_then(|content| content["entryId"].as_str())
                        == Some(record.entry_id.as_str());
                if still_visible {
                    vault.verify_object(record).await?;
                    return Ok(DownloadContentOutcome::Completed);
                }
                return Ok(DownloadContentOutcome::NeedsVerification);
            }
            if logical.stat(&target).await?.is_some() {
                return Ok(DownloadContentOutcome::NameConflict);
            }
            let (parent_id, _) = logical
                .download_directory(&Path {
                    path: self.directory.path.clone(),
                    reference: None,
                })
                .await?;
            ensure!(
                parent_id.as_deref() == Some(record.parent_id.as_str()),
                ResourceUnavailable("encrypted download publication directory changed")
            );
            let object = vault.object_path(&record.object_id).await?;
            if !vault
                .object_matches(
                    &record.object_id,
                    record.ciphertext_length,
                    &record.ciphertext_digest,
                )
                .await?
            {
                let source = stages::raw_file(encrypted_path, false)?;
                let length = source.metadata()?.len();
                let token = cancel.clone();
                let digest = tokio::task::spawn_blocking(move || hash_file(source, &token))
                    .await
                    .map_err(|_| PlatformFailure)??;
                ensure!(
                    length == record.ciphertext_length as u64 && digest == record.ciphertext_digest,
                    ResourceUnavailable("encrypted download stage changed")
                );
                authorized
                    .webdav()
                    .download_upload_stage(&object.path, encrypted_path, length)
                    .await?;
            }
            self.require_directory(&authorized, &logical).await?;
            if logical.stat(&target).await?.is_some() {
                return Ok(DownloadContentOutcome::NameConflict);
            }
            match vault.publish_download(record, &authorized.key).await {
                Ok(()) => Ok(DownloadContentOutcome::Completed),
                Err(_) => Ok(DownloadContentOutcome::NeedsVerification),
            }
        })
        .await
    }
}

struct CheckedSource {
    file: std::fs::File,
    size: u64,
    hasher: Sha256,
}

impl Read for CheckedSource {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read(bytes)?;
        self.size += read as u64;
        self.hasher.update(&bytes[..read]);
        Ok(read)
    }
}

async fn encrypt_stage(
    source: PathBuf,
    destination: PathBuf,
    size: u64,
    sha256: [u8; 32],
    key: Zeroizing<[u8; 32]>,
    scope: String,
    cancel: CancellationToken,
) -> Result<(i64, String)> {
    tokio::task::spawn_blocking(move || {
        let source_file = stages::raw_file(&source, false)?;
        ensure!(
            source_file.metadata()?.len() == size,
            ResourceUnavailable("download stage changed length")
        );
        ensure!(
            source != destination && source.parent() == destination.parent(),
            ResourceUnavailable("invalid encrypted download stage")
        );
        let parent = destination
            .parent()
            .context("download stage parent is unavailable")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        crate::runtime::config::restrict_private(temp.path(), false)?;
        let mut source = CheckedSource {
            file: source_file,
            size: 0,
            hasher: Sha256::new(),
        };
        let live = || {
            ensure!(
                !cancel.is_cancelled(),
                ResourceUnavailable("download password context is closed")
            );
            Ok(())
        };
        content_crypto::encrypt(&mut source, temp.as_file_mut(), &key, &scope, live)?;
        ensure!(
            source.size == size && <[u8; 32]>::from(source.hasher.finalize()) == sha256,
            ResourceUnavailable("download stage changed")
        );
        temp.as_file().sync_all()?;
        let length = i64::try_from(temp.as_file().metadata()?.len())?;
        let digest = hash_file(temp.as_file().try_clone()?, &cancel)?;
        live()?;
        temp.persist_noclobber(&destination)?;
        #[cfg(unix)]
        std::fs::File::open(parent)?.sync_all()?;
        Ok((length, digest))
    })
    .await
    .map_err(|_| PlatformFailure)?
}

#[cfg(test)]
mod tests;

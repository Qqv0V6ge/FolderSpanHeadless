use super::{devices::Channel, transport::Transport};
use crate::{
    management::{reply::ResourceUnavailable, session::Session},
    runtime::{access::Feature, downloads::validate_download_filename},
};
use anyhow::{Context, Result, ensure};
use prost::Message;
use sha2::{Digest, Sha256};
use std::{path::Path, sync::Arc};
use tokio_util::sync::CancellationToken;

#[derive(Message)]
struct PathRequest {
    #[prost(string, tag = "1")]
    path: String,
}

#[derive(Message)]
struct DownloadTargetRequest {
    #[prost(string, tag = "1")]
    directory: String,
    #[prost(string, tag = "2")]
    file_name: String,
    #[prost(string, tag = "3")]
    expected_directory_identity: String,
}

#[derive(Clone, Message)]
struct Directory {
    #[prost(string, tag = "1")]
    identity: String,
    #[prost(string, tag = "2")]
    separator: String,
}

#[derive(Message)]
struct Publication {
    #[prost(string, tag = "1")]
    directory: String,
    #[prost(string, tag = "2")]
    temporary_name: String,
    #[prost(string, tag = "3")]
    final_name: String,
    #[prost(int64, required, tag = "4")]
    size: i64,
    #[prost(string, tag = "5")]
    sha256: String,
    #[prost(string, optional, tag = "6")]
    file_identity: Option<String>,
    #[prost(string, optional, tag = "7")]
    directory_identity: Option<String>,
}

#[derive(Message)]
struct StageOpen {
    #[prost(string, tag = "1")]
    kind: String,
    #[prost(int64, tag = "3")]
    file_size: i64,
    #[prost(int64, tag = "5")]
    end_offset: i64,
    #[prost(bytes = "vec", tag = "6")]
    payload: Vec<u8>,
}

#[derive(Message)]
struct StageReply {
    #[prost(string, tag = "1")]
    identity: String,
}

#[derive(Message)]
struct RpcResult {
    #[prost(bool, tag = "1")]
    success: bool,
    #[prost(bytes = "vec", tag = "2")]
    data: Vec<u8>,
    #[prost(bool, tag = "5")]
    has_data: bool,
}

pub(crate) struct DownloadDevice {
    transport: Arc<Transport>,
    closed: CancellationToken,
    directory: String,
    identity: Directory,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DevicePublicationState {
    Published,
    Staged,
    Uncertain,
}

pub(crate) struct DownloadFile<'a> {
    pub temporary_name: &'a str,
    pub final_name: &'a str,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl DownloadDevice {
    pub(crate) async fn bind(
        session: &Session,
        handle: &str,
        directory: &str,
    ) -> Result<(Self, String)> {
        session.access.require(Feature::Devices)?;
        let channel = session
            .resource::<Channel>(handle)
            .map_err(|_| ResourceUnavailable("download device connection is unavailable"))?;
        let peer = channel.download_peer.as_ref().context(ResourceUnavailable(
            "download needs an authenticated device connection",
        ))?;
        let transport = channel
            .transport
            .lock()
            .unwrap()
            .clone()
            .context(ResourceUnavailable("device transfer is unavailable"))?;
        let identity = Self::inspect_directory(&transport, directory).await?;
        let bound = hex::encode(Sha256::digest(serde_json::to_vec(&(
            peer,
            directory,
            &identity.identity,
        ))?));
        Ok((
            Self {
                transport,
                closed: channel.cancel.clone(),
                directory: directory.into(),
                identity,
            },
            bound,
        ))
    }

    pub(crate) fn closed(&self) -> &CancellationToken {
        &self.closed
    }

    async fn inspect_directory(transport: &Transport, directory: &str) -> Result<Directory> {
        let request = PathRequest {
            path: directory.into(),
        };
        let response = transport
            .download_rpc("BindDownloadDirectory", request.encode_to_vec())
            .await?;
        let identity = Directory::decode(response.as_slice())?;
        ensure!(
            valid_identity(&identity.identity) && matches!(identity.separator.as_str(), "/" | "\\"),
            "invalid device download directory"
        );
        Ok(identity)
    }

    pub(crate) async fn check_directory(&self) -> Result<()> {
        let current = Self::inspect_directory(&self.transport, &self.directory).await?;
        ensure!(
            current.identity == self.identity.identity
                && current.separator == self.identity.separator,
            ResourceUnavailable("download device directory changed")
        );
        Ok(())
    }

    pub(crate) async fn exists(&self, name: &str) -> Result<bool> {
        validate_download_filename(name)?;
        let request = DownloadTargetRequest {
            directory: self.directory.clone(),
            file_name: name.into(),
            expected_directory_identity: self.identity.identity.clone(),
        };
        let body = self
            .transport
            .download_rpc("DownloadTargetExists", request.encode_to_vec())
            .await?;
        match value(&body)?.as_slice() {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(ResourceUnavailable("invalid device file status").into()),
        }
    }

    fn publication(
        &self,
        file: &DownloadFile<'_>,
        posted_identity: Option<&str>,
    ) -> Result<Publication> {
        Ok(Publication {
            directory: self.directory.clone(),
            temporary_name: file.temporary_name.into(),
            final_name: file.final_name.into(),
            size: file.size.try_into()?,
            sha256: hex::encode(file.sha256),
            file_identity: posted_identity.map(str::to_owned),
            directory_identity: Some(self.identity.identity.clone()),
        })
    }

    pub(crate) async fn stage(&self, file: &DownloadFile<'_>, source: &Path) -> Result<String> {
        let request = self.publication(file, None)?;
        let open = StageOpen {
            kind: "WriteDownloadStage".into(),
            file_size: request.size,
            end_offset: request.size,
            payload: request.encode_to_vec(),
        };
        let result = self
            .transport
            .send_download_stage(open.encode_to_vec(), source, file.size)
            .await?;
        let identity = StageReply::decode(result.as_slice())?.identity;
        ensure!(valid_identity(&identity), "invalid device download stage");
        Ok(identity)
    }

    pub(crate) async fn publish(&self, file: &DownloadFile<'_>, identity: &str) -> Result<bool> {
        let request = self.publication(file, Some(identity))?;
        let reply = self
            .transport
            .download_rpc("PublishDownloadWithIdentity", request.encode_to_vec())
            .await?;
        match value(&reply)?.as_slice() {
            [0] => Ok(false),
            [1] => Ok(true),
            _ => Err(ResourceUnavailable("invalid device publication acknowledgement").into()),
        }
    }

    pub(crate) async fn verify(
        &self,
        file: &DownloadFile<'_>,
        identity: &str,
    ) -> Result<DevicePublicationState> {
        let request = self.publication(file, Some(identity))?;
        let reply = self
            .transport
            .download_rpc("VerifyDownloadPublication", request.encode_to_vec())
            .await?;
        match value(&reply)?.as_slice() {
            [0] => Ok(DevicePublicationState::Published),
            [1] => Ok(DevicePublicationState::Staged),
            [2] => Ok(DevicePublicationState::Uncertain),
            _ => Err(ResourceUnavailable("invalid device publication state").into()),
        }
    }
}

fn valid_identity(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
}

fn value(response: &[u8]) -> Result<Vec<u8>> {
    let envelope = RpcResult::decode(response)?;
    ensure!(
        envelope.success && envelope.has_data,
        ResourceUnavailable("device download command failed")
    );
    Ok(envelope.data)
}

#[cfg(test)]
#[path = "download_tests.rs"]
mod tests;

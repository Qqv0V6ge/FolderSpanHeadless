use super::{Client, Download, Network, validate_reference};
use crate::{
    networks::DownloadPart,
    reply::{PlatformFailure, Reply, ResourceUnavailable},
    session::Session,
    storage_accounts::Storage,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};
use tokio::sync::{Mutex, mpsc};
use tokio_util::sync::CancellationToken;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Path {
    pub path: String,
    #[serde(default)]
    pub reference: Option<Value>,
}
impl Path {
    pub fn selected(&self, id: &str) -> Self {
        Self {
            path: self.path.clone(),
            reference: Some(json!({"id":id})),
        }
    }
    fn validate(&self) -> Result<()> {
        validate_reference(self.reference.as_ref())
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Version {
    pub file: Path,
    pub id: String,
    #[serde(default)]
    pub size: Option<i64>,
    #[serde(default)]
    pub updated_date: Option<i64>,
    #[serde(default)]
    pub connection_binding: String,
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Availability {
    Available,
    PermissionDenied,
    AuthorizationRequired,
    Unsupported,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Capabilities {
    pub features: BTreeMap<String, Availability>,
    pub upload: Option<Value>,
    pub share_roles: Vec<String>,
    pub share_expiry: bool,
}
impl Capabilities {
    pub fn require(&self, feature: &str) -> Result<()> {
        ensure!(
            self.features.get(feature) == Some(&Availability::Available),
            PlatformFailure
        );
        Ok(())
    }
    pub fn validate_share(&self, request: &ShareRequest) -> Result<()> {
        self.require(if request.kind == ShareKind::Link {
            "CREATE_LINK"
        } else {
            "INVITE_USER"
        })?;
        ensure!(
            self.share_roles.contains(&request.role),
            "unsupported storage sharing role"
        );
        ensure!(
            request.expires_at.is_none() || self.share_expiry,
            "unsupported storage sharing expiry"
        );
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum ShareKind {
    Link,
    Invitation,
}
#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ShareRequest {
    pub kind: ShareKind,
    pub role: String,
    #[serde(default)]
    pub recipient: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
}
impl ShareRequest {
    fn validate(&self) -> Result<()> {
        ensure!(
            !self.role.trim().is_empty()
                && self.role.encode_utf16().count() <= 128
                && !self.role.chars().any(char::is_control),
            "invalid storage sharing role"
        );
        ensure!(
            (self.kind == ShareKind::Invitation)
                == self
                    .recipient
                    .as_ref()
                    .is_some_and(|v| !v.trim().is_empty()),
            "invalid storage sharing recipient"
        );
        ensure!(
            self.recipient.as_ref().is_none_or(
                |v| v.encode_utf16().count() <= 1024 && !v.chars().any(char::is_control)
            ),
            "invalid storage sharing recipient"
        );
        ensure!(
            self.expires_at.is_none_or(|v| v > 0),
            "invalid storage sharing expiry"
        );
        Ok(())
    }
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Share {
    pub file: Path,
    pub id: String,
    pub kind: ShareKind,
    pub role: String,
    #[serde(default)]
    pub recipient: Option<String>,
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default = "yes")]
    pub can_revoke: bool,
    #[serde(default)]
    pub connection_binding: String,
}
fn yes() -> bool {
    true
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    handle: String,
    #[serde(default)]
    path: Path,
    #[serde(default)]
    cursor: Option<String>,
    #[serde(default)]
    size: i64,
    #[serde(default)]
    version: Option<Version>,
    #[serde(default)]
    share: Option<Share>,
    #[serde(default)]
    share_request: Option<ShareRequest>,
    #[serde(default)]
    confirmed: bool,
    #[serde(default)]
    task_key: i64,
    #[serde(default)]
    upload_reference: Option<Value>,
    #[serde(default)]
    upload_handle: String,
}
impl Request {
    fn validate(&self) -> Result<()> {
        self.path.validate()?;
        if let Some(v) = &self.version {
            v.file.validate()?;
        }
        if let Some(s) = &self.share {
            s.file.validate()?;
        }
        if let Some(r) = &self.share_request {
            r.validate()?;
        }
        Ok(())
    }
}
impl Client {
    async fn advanced_capabilities(&self, path: &Path) -> Result<Capabilities> {
        match self {
            Self::Nextcloud(c) => c.advanced_capabilities(path).await,
            _ => Ok(Capabilities::default()),
        }
    }
    async fn read_version(
        &self,
        version: &Version,
        output: &mpsc::Sender<DownloadPart>,
    ) -> Result<()> {
        match self {
            Self::Nextcloud(c) => c.read_version(version, output).await,
            _ => Err(PlatformFailure.into()),
        }
    }
}
pub(super) async fn handle(
    store: Option<&Arc<Storage>>,
    method: &str,
    operation: &str,
    query: &std::collections::HashMap<String, String>,
    body: &[u8],
    session: &Arc<Session>,
) -> Result<Reply> {
    if method == "PUT" && operation == "upload-chunk" {
        let _ = session.resource_value(query.get("handle").context("upload handle required")?)?;
        // No resumable session can be created by the ordinary providers implemented here.
        return Err(ResourceUnavailable("not an upload handle").into());
    }
    ensure!(method == "POST", "unsupported storage operation method");
    let input: Request = serde_json::from_slice(body)?;
    input.validate()?;
    if ["upload-query", "upload-finish", "upload-cancel"].contains(&operation) {
        let _ = session.resource_value(&input.handle)?;
        return Err(ResourceUnavailable("not an upload handle").into());
    }
    let network = session.resource::<Network>(&input.handle)?;
    ensure!(
        !network.cancel.is_cancelled(),
        ResourceUnavailable("network connection closed")
    );
    if operation.starts_with("upload-persistence-") {
        let store = store.context(PlatformFailure)?;
        if operation == "upload-persistence-owner" {
            return Ok(Reply::json(store.upload_owner()?));
        }
        let reference = input
            .upload_reference
            .as_ref()
            .context("upload reference required")?;
        ensure!(
            reference.get("connectionId").and_then(Value::as_str) == Some(&network.identity),
            "upload connection changed"
        );
        if operation == "upload-persistence-save" {
            let _ = session.resource_value(&input.upload_handle)?;
            return Err(ResourceUnavailable("not an upload handle").into());
        }
        validate_upload_reference(reference)?;
        ensure!(
            reference["ownerRuntimeId"].as_str() == Some(&store.upload_owner()?),
            ResourceUnavailable("Upload session belongs to another Runtime")
        );
        let _ = input.task_key;
        return Ok(match operation {
            "upload-persistence-load" => Reply::json(Value::Null),
            "upload-persistence-delete" => Reply::json(true),
            _ => Reply::error(404, "not_found", "unknown storage persistence operation"),
        });
    }
    if operation == "version-restore" {
        ensure!(input.version.is_some(), "storage version required");
    }
    if operation == "share-create" {
        ensure!(
            input.share_request.is_some(),
            "storage share request required"
        );
    }
    if operation == "share-revoke" {
        ensure!(input.share.is_some(), "storage share required");
    }
    let client = &network.client;
    if operation == "version-read" {
        let version = input.version.context("storage version required")?;
        let client = client.transfer()?;
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let (output, receiver) = mpsc::channel(1);
        let (start, started) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            if started.await.is_err() {
                return;
            }
            let result = tokio::select! {
                _=stop.cancelled()=>return,
                result=client.read_version(&version,&output)=>result,
            };
            if let Err(error) = result {
                let _ = output.send(Err(error)).await;
            }
        });
        let close = cancel.clone();
        let id = session.own_with_cleanup(
            Download {
                output: Mutex::new(receiver),
                cancel,
            },
            move || close.cancel(),
            task,
        )?;
        let _ = start.send(());
        return Ok(Reply::json(json!({"id":id})));
    }
    let result = async {
        if operation == "capabilities" {
            return Ok(Reply::json(
                client.advanced_capabilities(&input.path).await?,
            ));
        }
        if let Client::Nextcloud(c) = client {
            return Ok(match operation {
                "versions" => Reply::json(c.versions(&input.path, input.cursor.as_deref()).await?),
                "version-restore" => Reply::json(
                    c.restore_version(
                        input.version.as_ref().context("storage version required")?,
                        input.confirmed,
                    )
                    .await?,
                ),
                "shares" => Reply::json(c.shares(&input.path, input.cursor.as_deref()).await?),
                "share-create" => Reply::json(
                    c.create_share(
                        &input.path,
                        input
                            .share_request
                            .as_ref()
                            .context("storage share request required")?,
                        input.confirmed,
                        &network.cancel,
                    )
                    .await?,
                ),
                "share-revoke" => {
                    c.revoke_share(input.share.as_ref().context("storage share required")?)
                        .await?;
                    Reply::json(json!({}))
                }
                "upload-start" => {
                    let _ = input.size;
                    return Err(PlatformFailure.into());
                }
                _ => Reply::error(404, "not_found", "unknown advanced storage operation"),
            });
        }
        match operation {
            "versions" | "version-restore" | "shares" | "share-create" | "share-revoke"
            | "upload-start" => Err(PlatformFailure.into()),
            _ => Ok(Reply::error(
                404,
                "not_found",
                "unknown advanced storage operation",
            )),
        }
    };
    tokio::select! {
        _=network.cancel.cancelled()=>Err(ResourceUnavailable("network connection closed").into()),
        result=result=>result,
    }
}
fn validate_upload_reference(v: &Value) -> Result<()> {
    ensure!(v.is_object(), "invalid upload reference");
    let allowed = [
        "schemaVersion",
        "sessionId",
        "ownerRuntimeId",
        "connectionId",
        "source",
        "target",
        "sourceVersion",
        "confirmedOffset",
        "expiresAt",
    ];
    ensure!(
        v.as_object()
            .unwrap()
            .keys()
            .all(|k| allowed.contains(&k.as_str())),
        "unknown upload reference field"
    );
    ensure!(
        v.get("schemaVersion").map_or(Some(1), Value::as_i64) == Some(1),
        "unsupported upload reference schema"
    );
    let id = v
        .get("sessionId")
        .and_then(Value::as_str)
        .context("upload session ID required")?;
    ensure!(
        id.len() == 36
            && id
                .bytes()
                .enumerate()
                .all(|(i, b)| if [8, 13, 18, 23].contains(&i) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }),
        "invalid upload session ID"
    );
    for key in ["ownerRuntimeId", "connectionId", "sourceVersion"] {
        ensure!(
            v.get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty()),
            "incomplete upload reference"
        );
    }
    for key in ["confirmedOffset", "expiresAt"] {
        ensure!(
            v.get(key)
                .map_or(Some(0), Value::as_i64)
                .is_some_and(|n| n >= 0),
            "invalid upload progress"
        );
    }
    for key in ["source", "target"] {
        let endpoint = v
            .get(key)
            .and_then(Value::as_object)
            .context("upload endpoint required")?;
        ensure!(
            endpoint
                .keys()
                .all(|k| ["protocol", "protocolId", "path", "storageReference"]
                    .contains(&k.as_str())),
            "unknown endpoint field"
        );
        ensure!(
            endpoint
                .get("protocol")
                .map_or(Some("Local"), Value::as_str)
                .is_some_and(|s| ["Local", "Device", "Share", "Network"].contains(&s)),
            "invalid endpoint protocol"
        );
        for key in ["protocolId", "path"] {
            ensure!(
                endpoint.get(key).is_none_or(Value::is_string),
                "invalid upload endpoint"
            );
        }
        validate_reference(endpoint.get("storageReference").filter(|v| !v.is_null()))?;
    }
    Ok(())
}

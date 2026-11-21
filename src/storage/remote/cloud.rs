mod sharing;
mod upload;
mod versions;
use crate::{
    management::reply::{PlatformFailure, ResourceUnavailable},
    storage::{
        accounts::{Storage, read_json, string},
        http::{HttpStatus, success},
        remote::{
            http_directory::client,
            nextcloud::reference,
            {DownloadPart, Entry, advanced::Path, safe_segment},
        },
    },
};
use anyhow::{Context, Result, ensure};
use reqwest::{Client, Method, RequestBuilder};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;
pub(crate) use upload::{Status, UploadSession};
use url::Url;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Backend {
    Google,
    Dropbox,
}
impl Backend {
    fn protocol(self) -> &'static str {
        match self {
            Self::Google => "GoogleDrive",
            Self::Dropbox => "Dropbox",
        }
    }
}
#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Options {
    account_id: String,
    connection_id: String,
    root_id: String,
    library_id: String,
    read_only: bool,
}
#[derive(Clone)]
pub struct Cloud {
    backend: Backend,
    options: Options,
    store: Arc<Storage>,
    client: Client,
    cancelled: Arc<Mutex<HashSet<String>>>,
    #[cfg(test)]
    peer: Option<Url>,
}
#[derive(Clone)]
struct Node {
    id: String,
    name: String,
    directory: bool,
    size: i64,
    modified: i64,
    parents: Vec<String>,
    native_path: String,
    symbolic_link: bool,
}
#[derive(Debug)]
struct Missing;
impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Storage entry not found")
    }
}
impl std::error::Error for Missing {}
fn long(value: &Value, key: &str) -> Option<i64> {
    value
        .get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
}
fn timestamp(value: &Value, key: &str) -> i64 {
    value
        .get(key)
        .and_then(Value::as_str)
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp_millis())
        .unwrap_or(0)
}
fn array<'a>(value: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    value
        .get(key)
        .and_then(Value::as_array)
        .context(ResourceUnavailable("invalid cloud page"))
}
fn boolean(value: &Value) -> Option<bool> {
    value.as_bool().or_else(|| value.as_str()?.parse().ok())
}
fn retryable(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<HttpStatus>()
        .is_some_and(|s| s.0 == 429 || (500..=599).contains(&s.0))
        || error
            .downcast_ref::<reqwest::Error>()
            .is_some_and(|e| e.is_connect() || e.is_timeout() || e.is_body() || e.is_request())
}
fn dropbox_header(value: &Value) -> String {
    let json = value.to_string();
    let mut result = String::new();
    for unit in json.encode_utf16() {
        if (32..=126).contains(&unit) {
            result.push(char::from(unit as u8));
        } else {
            use std::fmt::Write;
            let _ = write!(result, "\\u{unit:04x}");
        }
    }
    result
}
impl Cloud {
    async fn selected(&self, path: &Path, file_only: bool) -> Result<Node> {
        let value = self.resolve(path, &self.root().await?).await?;
        ensure!(
            !value.symbolic_link && (!file_only || !value.directory),
            "Select a regular storage file"
        );
        Ok(value)
    }
    pub fn new(protocol: &str, extras: &Value, store: Arc<Storage>) -> Result<Self> {
        let backend = match protocol {
            "GoogleDrive" => Backend::Google,
            "Dropbox" => Backend::Dropbox,
            _ => anyhow::bail!("invalid official cloud provider"),
        };
        Ok(Self {
            backend,
            options: serde_json::from_value(extras.get("cloud").cloned().unwrap_or(json!({})))?,
            store,
            client: client()?,
            cancelled: Arc::new(Mutex::new(HashSet::new())),
            #[cfg(test)]
            peer: None,
        })
    }
    fn root_id(&self) -> &str {
        if self.options.root_id.trim().is_empty() {
            match self.backend {
                Backend::Google => "root",
                Backend::Dropbox => "__root__",
            }
        } else {
            &self.options.root_id
        }
    }
    fn binding(&self) -> String {
        json!([
            self.backend.protocol(),
            self.options.account_id,
            self.options.connection_id,
            self.root_id(),
            self.options.library_id
        ])
        .to_string()
    }
    pub fn capabilities(&self) -> Value {
        let account = self
            .store
            .credential(
                self.backend.protocol(),
                "",
                &self.options.account_id,
                &self.options.library_id,
            )
            .ok();
        let read = account.is_some();
        let write = account.is_some_and(|a| !a.read_only && !self.options.read_only);
        json!({"read":read,"write":write,"delete":write,"rename":write,"sync":true})
    }
    pub fn writable(&self) -> bool {
        self.capabilities()["write"] == true
    }
    fn raw_request(&self, method: Method, url: Url) -> RequestBuilder {
        #[cfg(test)]
        let url = if let Some(peer) = &self.peer {
            let mut mapped = peer.clone();
            mapped.set_path(&format!("/{}{}", url.host_str().unwrap(), url.path()));
            mapped.set_query(url.query());
            mapped
        } else {
            url
        };
        self.client.request(method, url)
    }
    async fn request(&self, method: Method, url: Url) -> Result<RequestBuilder> {
        let token = self
            .store
            .cloud_token(
                self.backend.protocol(),
                &self.options.account_id,
                &self.options.library_id,
            )
            .await?;
        Ok(self.raw_request(method, url).bearer_auth(token))
    }
    async fn json(&self, method: Method, url: Url, body: Option<Value>) -> Result<Value> {
        let mut request = self.request(method, url).await?;
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.context(PlatformFailure)?;
        read_json(success(response)?, 8 * 1024 * 1024).await
    }
    async fn empty(&self, method: Method, url: Url, body: Option<Value>) -> Result<()> {
        let mut request = self.request(method, url).await?;
        if let Some(body) = body {
            request = request.json(&body);
        }
        success(request.send().await.context(PlatformFailure)?)?;
        Ok(())
    }
    async fn read_json(&self, method: Method, url: Url, body: Option<Value>) -> Result<Value> {
        for attempt in 0..3 {
            match self.json(method.clone(), url.clone(), body.clone()).await {
                Ok(value) => return Ok(value),
                Err(error) if attempt < 2 && retryable(&error) => {
                    tokio::time::sleep(Duration::from_millis(if attempt == 0 { 250 } else { 500 }))
                        .await;
                }
                Err(error) => return Err(error),
            }
        }
        unreachable!()
    }
    fn google_url(&self, id: &str, upload: bool, parameters: &[(&str, String)]) -> Result<Url> {
        let mut url = Url::parse(if upload {
            "https://www.googleapis.com/upload/drive/v3/files"
        } else {
            "https://www.googleapis.com/drive/v3/files"
        })?;
        if !id.is_empty() {
            url.path_segments_mut().unwrap().push(id);
        }
        url.query_pairs_mut()
            .append_pair("supportsAllDrives", "true");
        for (name, value) in parameters {
            url.query_pairs_mut().append_pair(name, value);
        }
        Ok(url)
    }
    fn rpc(operation: &str) -> Result<Url> {
        Ok(Url::parse(&format!(
            "https://api.dropboxapi.com/2/files/{operation}"
        ))?)
    }
    fn content(operation: &str) -> Result<Url> {
        Ok(Url::parse(&format!(
            "https://content.dropboxapi.com/2/files/{operation}"
        ))?)
    }

    pub(crate) async fn content_manifest_exists(&self) -> Result<bool> {
        ensure!(
            self.backend == Backend::Dropbox,
            "content manifest is not supported by this provider"
        );
        let path = self
            .root()
            .await?
            .native_path
            .trim_end_matches('/')
            .to_owned()
            + "/.folderspan-content.json";
        for attempt in 0..3 {
            let result = async {
                let response = self
                    .request(Method::POST, Self::content("download")?)
                    .await?
                    .header("Dropbox-API-Arg", dropbox_header(&json!({"path":path})))
                    .send()
                    .await
                    .context(PlatformFailure)?;
                if response.status() == reqwest::StatusCode::CONFLICT {
                    let error = read_json(response, 64 * 1024).await?;
                    if error["error_summary"]
                        .as_str()
                        .is_some_and(|s| s.starts_with("path/not_found/"))
                    {
                        return Ok(false);
                    }
                    return Err(anyhow::Error::new(HttpStatus(409)).context(PlatformFailure));
                }
                let response = success(response)?;
                let metadata: Value = serde_json::from_str(
                    response
                        .headers()
                        .get("Dropbox-API-Result")
                        .context(ResourceUnavailable("content manifest revision missing"))?
                        .to_str()?,
                )?;
                let revision = string(&metadata, "rev")?;
                ensure!(
                    (9..=128).contains(&revision.len())
                        && revision
                            .bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                    "invalid Dropbox content manifest revision"
                );
                crate::storage::http::body(response, 4 * 1024 * 1024).await?;
                Ok(true)
            }
            .await;
            match result {
                Err(error) if attempt < 2 && retryable(&error) => {
                    tokio::time::sleep(Duration::from_millis(if attempt == 0 { 250 } else { 500 }))
                        .await;
                }
                value => return value,
            }
        }
        unreachable!()
    }
    fn parse(&self, value: &Value) -> Result<Node> {
        let (directory, symbolic) = match self.backend {
            Backend::Google => {
                ensure!(
                    boolean(&value["trashed"]) != Some(true),
                    ResourceUnavailable("Google Drive item is in the trash")
                );
                let mime = string(value, "mimeType")?;
                (
                    mime == "application/vnd.google-apps.folder",
                    mime == "application/vnd.google-apps.shortcut",
                )
            }
            Backend::Dropbox => {
                let tag = string(value, ".tag")?;
                ensure!(
                    matches!(tag.as_str(), "file" | "folder"),
                    ResourceUnavailable("Unsupported Dropbox entry")
                );
                (tag == "folder", false)
            }
        };
        Ok(Node {
            id: string(value, "id")?,
            name: string(value, "name")?,
            directory,
            size: long(value, "size").unwrap_or(-1),
            modified: timestamp(
                value,
                if self.backend == Backend::Google {
                    "modifiedTime"
                } else {
                    "server_modified"
                },
            ),
            parents: if self.backend == Backend::Google {
                value
                    .get("parents")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|p| match p {
                        Value::String(s) => Ok(s.clone()),
                        Value::Number(n) => Ok(n.to_string()),
                        Value::Bool(b) => Ok(b.to_string()),
                        _ => Err(ResourceUnavailable("invalid cloud parent").into()),
                    })
                    .collect::<Result<_>>()?
            } else {
                vec![]
            },
            native_path: if self.backend == Backend::Dropbox {
                string(value, "path_display")?
            } else {
                String::new()
            },
            symbolic_link: symbolic,
        })
    }
    async fn node(&self, id: &str) -> Result<Node> {
        if self.backend == Backend::Dropbox && id == "__root__" {
            return Ok(Node {
                id: id.into(),
                name: "/".into(),
                directory: true,
                size: -1,
                modified: 0,
                parents: vec![],
                native_path: String::new(),
                symbolic_link: false,
            });
        }
        let value = if self.backend == Backend::Google {
            self.json(
                Method::GET,
                self.google_url(
                    id,
                    false,
                    &[(
                        "fields",
                        "id,name,mimeType,size,modifiedTime,parents,trashed".into(),
                    )],
                )?,
                None,
            )
            .await?
        } else {
            self.read_json(
                Method::POST,
                Self::rpc("get_metadata")?,
                Some(json!({"path":id})),
            )
            .await?
        };
        self.parse(&value)
    }
    async fn children(&self, directory: &Node) -> Result<Vec<Node>> {
        let mut cursor = None::<String>;
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for _ in 0..10_000 {
            let (items, next) = if self.backend == Backend::Google {
                let parent = directory.id.replace('\\', "\\\\").replace('\'', "\\'");
                let mut params = vec![
                    ("q", format!("'{parent}' in parents and trashed = false")),
                    (
                        "fields",
                        "nextPageToken,files(id,name,mimeType,size,modifiedTime,parents,trashed)"
                            .into(),
                    ),
                    ("pageSize", "1000".into()),
                    ("includeItemsFromAllDrives", "true".into()),
                ];
                if let Some(cursor) = &cursor {
                    params.push(("pageToken", cursor.clone()));
                }
                let page = self
                    .json(Method::GET, self.google_url("", false, &params)?, None)
                    .await?;
                (
                    array(&page, "files")?
                        .iter()
                        .map(|n| self.parse(n))
                        .collect::<Result<Vec<_>>>()?,
                    page.get("nextPageToken")
                        .filter(|v| !v.is_null())
                        .map(|_| string(&page, "nextPageToken"))
                        .transpose()?,
                )
            } else {
                let (op, body) = if let Some(cursor) = &cursor {
                    ("list_folder/continue", json!({"cursor":cursor}))
                } else {
                    (
                        "list_folder",
                        json!({"path":if directory.id=="__root__"{""}else{&directory.id},
                        "recursive":false,"include_deleted":false,"limit":2000}),
                    )
                };
                let page = self
                    .read_json(Method::POST, Self::rpc(op)?, Some(body))
                    .await?;
                let more = boolean(&page["has_more"]).context(ResourceUnavailable(
                    "Dropbox page has no continuation status",
                ))?;
                (
                    array(&page, "entries")?
                        .iter()
                        .map(|n| self.parse(n))
                        .collect::<Result<Vec<_>>>()?,
                    if more {
                        Some(string(&page, "cursor")?)
                    } else {
                        None
                    },
                )
            };
            ensure!(
                items.len() <= 500_000 - entries.len(),
                ResourceUnavailable("Storage directory exceeds the entry limit")
            );
            entries.extend(items);
            let Some(next) = next.filter(|s| !s.is_empty()) else {
                return Ok(entries);
            };
            ensure!(
                next.encode_utf16().count() <= 64 * 1024 && seen.insert(next.clone()),
                ResourceUnavailable("Storage pagination cursor cycle")
            );
            cursor = Some(next);
        }
        Err(ResourceUnavailable("Storage directory exceeds the page limit").into())
    }
    async fn root(&self) -> Result<Node> {
        let root = self.node(self.root_id()).await?;
        ensure!(
            root.directory && !root.symbolic_link,
            ResourceUnavailable("Storage root is not a directory")
        );
        Ok(root)
    }
    async fn within_root(&self, value: &Node, root: &Node) -> Result<bool> {
        if self.backend == Backend::Dropbox {
            let prefix = root.native_path.trim_end_matches('/').to_lowercase();
            let path = value.native_path.to_lowercase();
            return Ok(prefix.is_empty()
                || path == prefix
                || path.starts_with(&format!("{prefix}/")));
        }
        if value.id == root.id {
            return Ok(true);
        }
        let mut pending = VecDeque::from(value.parents.clone());
        let mut visited = HashSet::from([value.id.clone()]);
        for _ in 0..256 {
            let Some(id) = pending.pop_front() else {
                return Ok(false);
            };
            if id == root.id {
                return Ok(true);
            }
            ensure!(
                visited.insert(id.clone()),
                ResourceUnavailable("Cloud storage parent cycle")
            );
            pending.extend(self.node(&id).await?.parents);
        }
        Err(ResourceUnavailable("Cloud storage parent chain exceeds its limit").into())
    }
    fn components(path: &str) -> Result<Vec<&str>> {
        ensure!(
            path.is_empty() || path.starts_with('/'),
            "Storage path must be absolute within its root"
        );
        ensure!(
            path.encode_utf16().count() <= 16 * 1024 && !path.chars().any(char::is_control),
            "Invalid storage path"
        );
        let parts = path.trim_matches('/');
        let parts = if parts.is_empty() {
            vec![]
        } else {
            parts.split('/').collect::<Vec<_>>()
        };
        ensure!(
            parts.iter().all(|s| safe_segment(s)),
            "Invalid storage path component"
        );
        Ok(parts)
    }
    async fn child(&self, parent: &Node, name: &str) -> Result<Node> {
        ensure!(
            parent.directory && !parent.symbolic_link,
            ResourceUnavailable("Storage parent is not a directory")
        );
        let mut matches = self
            .children(parent)
            .await?
            .into_iter()
            .filter(|n| n.name == name);
        let value = matches.next().context(Missing).context(PlatformFailure)?;
        ensure!(
            matches.next().is_none(),
            ResourceUnavailable("Storage path is ambiguous; select the item from the file list")
        );
        Ok(value)
    }
    async fn resolve(&self, path: &Path, root: &Node) -> Result<Node> {
        let id = reference(path.reference.as_ref(), "id")?;
        if !id.is_empty() {
            let value = if id == self.root_id() || id == root.id {
                root.clone()
            } else {
                self.node(&id).await?
            };
            ensure!(
                self.within_root(&value, root).await?,
                ResourceUnavailable("Storage item leaves the configured root")
            );
            return Ok(value);
        }
        let mut parent = root.clone();
        let mut parts = Self::components(&path.path)?;
        let ancestor = reference(path.reference.as_ref(), "ancestorId")?;
        if !ancestor.is_empty() {
            let ancestor_path = reference(path.reference.as_ref(), "ancestorPath")?;
            let ancestor_path = ancestor_path.trim_end_matches('/');
            ensure!(
                path.path == ancestor_path || path.path.starts_with(&format!("{ancestor_path}/")),
                "Storage path leaves its selected ancestor"
            );
            parent = self.node(&ancestor).await?;
            ensure!(
                self.within_root(&parent, root).await?,
                ResourceUnavailable("Storage ancestor leaves the configured root")
            );
            parts = if path.path == ancestor_path {
                vec![]
            } else {
                path.path[ancestor_path.len() + 1..]
                    .trim_matches('/')
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            ensure!(
                parts.iter().all(|s| safe_segment(s)),
                "Invalid storage path component"
            );
        }
        for part in parts {
            parent = self.child(&parent, part).await?;
        }
        Ok(parent)
    }
    async fn parent(&self, path: &Path, root: &Node) -> Result<(Node, String)> {
        let parts = Self::components(&path.path)?;
        ensure!(!parts.is_empty(), "Storage root cannot be modified");
        let parent_path = format!("/{}", parts[..parts.len() - 1].join("/"));
        let id = reference(path.reference.as_ref(), "parentId")?;
        let parent = if !id.is_empty() {
            self.node(&id).await?
        } else {
            let mut reference = path.reference.clone();
            if let Some(r) = reference.as_mut() {
                r["id"] = json!("");
                r["parentId"] = json!("");
            }
            self.resolve(
                &Path {
                    path: parent_path,
                    reference,
                },
                root,
            )
            .await?
        };
        ensure!(
            parent.directory && !parent.symbolic_link && self.within_root(&parent, root).await?,
            ResourceUnavailable("Invalid storage parent")
        );
        Ok((parent, parts.last().unwrap().to_string()))
    }
    fn entry(&self, node: &Node, path: &str, parent_id: Option<&str>) -> Result<Entry> {
        ensure!(
            (1..=4096).contains(&node.id.encode_utf16().count())
                && !node.id.chars().any(char::is_control),
            "Invalid storage item ID"
        );
        Ok(Entry {
            name: node.name.clone(),
            path: path.into(),
            is_directory: node.directory,
            size: node.size,
            created_date: 0,
            updated_date: node.modified,
            is_hidden: node.name.starts_with('.'),
            is_symbolic_link: node.symbolic_link,
            is_symbolic_link_known: true,
            reference: Some(json!({"id":node.id,
                "parentId":parent_id.unwrap_or_else(||if node.parents.len()==1{&node.parents[0]}else{""})})),
        })
    }
    pub async fn stat(&self, path: &str, reference: Option<&Value>) -> Result<Entry> {
        self.entry(
            &self
                .resolve(
                    &Path {
                        path: path.into(),
                        reference: reference.cloned(),
                    },
                    &self.root().await?,
                )
                .await?,
            path,
            None,
        )
    }
    pub async fn list(&self, path: &str, reference: Option<&Value>) -> Result<Vec<Entry>> {
        let node = self
            .resolve(
                &Path {
                    path: path.into(),
                    reference: reference.cloned(),
                },
                &self.root().await?,
            )
            .await?;
        ensure!(
            node.directory && !node.symbolic_link,
            ResourceUnavailable("Storage item is not a directory")
        );
        let mut ids = HashSet::new();
        self.children(&node)
            .await?
            .iter()
            .map(|child| {
                ensure!(
                    ids.insert(child.id.clone()),
                    ResourceUnavailable("Cloud storage returned a duplicate item ID")
                );
                self.entry(
                    child,
                    &format!("{}/{}", path.trim_end_matches('/'), child.name),
                    Some(&node.id),
                )
            })
            .collect()
    }
    async fn upload_target(&self, path: &Path) -> Result<(Node, String, Option<Node>)> {
        ensure!(
            self.writable(),
            ResourceUnavailable("Storage account is read-only")
        );
        let root = self.root().await?;
        if !reference(path.reference.as_ref(), "id")?.is_empty() {
            let existing = self.resolve(path, &root).await?;
            ensure!(
                !existing.directory && !existing.symbolic_link,
                ResourceUnavailable("Storage destination is not a regular file")
            );
            let id = if existing.parents.len() == 1 {
                existing.parents[0].clone()
            } else {
                reference(path.reference.as_ref(), "parentId")?
            };
            let parent = if !id.is_empty() {
                self.node(&id).await?
            } else {
                self.parent(path, &root).await?.0
            };
            ensure!(
                parent.directory && self.within_root(&parent, &root).await?,
                ResourceUnavailable("Storage upload parent leaves the configured root")
            );
            return Ok((parent, existing.name.clone(), Some(existing)));
        }
        let (parent, name) = self.parent(path, &root).await?;
        let matches = self
            .children(&parent)
            .await?
            .into_iter()
            .filter(|n| n.name == name)
            .collect::<Vec<_>>();
        ensure!(
            matches.len() <= 1,
            ResourceUnavailable("Storage destination is ambiguous; select the item to replace")
        );
        ensure!(
            matches.iter().all(|n| !n.directory && !n.symbolic_link),
            ResourceUnavailable("Storage destination is not a regular file")
        );
        Ok((parent, name, matches.into_iter().next()))
    }
    async fn move_node(&self, node: &Node, parent: &Node, name: &str) -> Result<()> {
        if self.backend == Backend::Google {
            let params = if node.parents.contains(&parent.id) {
                vec![]
            } else {
                vec![
                    ("addParents", parent.id.clone()),
                    ("removeParents", node.parents.join(",")),
                ]
            };
            self.json(
                Method::PATCH,
                self.google_url(&node.id, false, &params)?,
                Some(json!({"name":name})),
            )
            .await?;
        } else {
            self.json(Method::POST,Self::rpc("move_v2")?,Some(json!({"from_path":node.id,
                "to_path":format!("{}/{}",parent.native_path.trim_end_matches('/'),name),"autorename":false}))).await?;
        }
        Ok(())
    }
    pub async fn mutate(
        &self,
        operation: &str,
        path: &str,
        destination: &str,
        directory: bool,
        reference_value: Option<&Value>,
        new_reference: Option<&Value>,
    ) -> Result<bool> {
        ensure!(
            self.writable(),
            ResourceUnavailable("Storage account is read-only")
        );
        let selected = Path {
            path: path.into(),
            reference: reference_value.cloned(),
        };
        if operation == "/create" {
            let (tx, rx) = mpsc::channel(1);
            drop(tx);
            return self
                .upload(path, 0, rx, Arc::new(AtomicU64::new(0)), reference_value)
                .await;
        }
        if matches!(operation, "/copy" | "/delete-empty-directory") {
            return Err(PlatformFailure.into());
        }
        let root = self.root().await?;
        if operation == "/mkdir" {
            if !reference(reference_value, "id")?.is_empty() {
                let existing = self.resolve(&selected, &root).await?;
                ensure!(
                    existing.directory && !existing.symbolic_link,
                    ResourceUnavailable("Storage destination is not a directory")
                );
            } else {
                let (parent, name) = self.parent(&selected, &root).await?;
                let matches = self
                    .children(&parent)
                    .await?
                    .into_iter()
                    .filter(|n| n.name == name)
                    .collect::<Vec<_>>();
                ensure!(
                    matches.len() <= 1 && matches.iter().all(|n| n.directory && !n.symbolic_link),
                    ResourceUnavailable(
                        "Storage directory destination is ambiguous or not a directory"
                    )
                );
                if matches.is_empty() {
                    if self.backend == Backend::Google {
                        self.json(Method::POST,self.google_url("",false,&[])?,Some(json!({"name":name,"mimeType":"application/vnd.google-apps.folder","parents":[parent.id]}))).await?.get("id").context(ResourceUnavailable("missing cloud directory ID"))?;
                    } else {
                        self.json(Method::POST,Self::rpc("create_folder_v2")?,Some(json!({"path":format!("{}/{}",parent.native_path.trim_end_matches('/'),name),"autorename":false}))).await?;
                    }
                }
            }
            return Ok(true);
        }
        let value = self.resolve(&selected, &root).await?;
        ensure!(
            value.id != root.id,
            ResourceUnavailable("Storage root cannot be modified")
        );
        if operation == "/delete" {
            ensure!(
                value.directory == directory,
                ResourceUnavailable("Invalid storage deletion target")
            );
            if self.backend == Backend::Google {
                let response = self
                    .request(Method::DELETE, self.google_url(&value.id, false, &[])?)
                    .await?
                    .send()
                    .await
                    .context(PlatformFailure)?;
                success(response)?;
            } else {
                self.json(
                    Method::POST,
                    Self::rpc("delete_v2")?,
                    Some(json!({"path":value.id})),
                )
                .await?;
            }
            return Ok(true);
        }
        let target = if operation == "/rename" {
            let same =
                path.rsplit_once('/').map(|p| p.0) == destination.rsplit_once('/').map(|p| p.0);
            let fresh = value
                .parents
                .first()
                .filter(|_| same && value.parents.len() == 1);
            Path {
                path: destination.into(),
                reference: fresh
                    .map(|id| json!({"parentId":id}))
                    .or_else(|| for_path(reference_value, path, destination, value.directory)),
            }
        } else {
            Path {
                path: destination.into(),
                reference: new_reference.cloned(),
            }
        };
        let (parent, name) = self.parent(&target, &root).await?;
        if operation == "/move" {
            let source = Self::components(path)?;
            let target = Self::components(destination)?;
            ensure!(
                !source.is_empty() && !target.is_empty() && source != target,
                "Invalid move path"
            );
            ensure!(
                !value.symbolic_link,
                ResourceUnavailable("Invalid move source")
            );
            ensure!(
                !value.directory || !self.within_root(&parent, &value).await?,
                ResourceUnavailable("Cannot move a directory into itself")
            );
            ensure!(
                self.children(&parent).await?.iter().all(|n| n.name != name),
                ResourceUnavailable("Move target already exists")
            );
        } else {
            ensure!(operation == "/rename", "Unknown cloud operation");
        }
        self.move_node(&value, &parent, &name).await?;
        Ok(true)
    }
}
fn for_path(value: Option<&Value>, old: &str, new: &str, directory: bool) -> Option<Value> {
    let r = value?;
    if old == new {
        return Some(r.clone());
    }
    if r.get("content").is_some_and(|v| !v.is_null()) {
        if directory && new.starts_with(&format!("{}/", old.trim_end_matches('/'))) {
            let mut content = r["content"].clone();
            let path = content["ordinaryPath"]
                .as_str()
                .unwrap_or("")
                .trim_matches('/');
            let relative = &new[old.trim_end_matches('/').len() + 1..];
            content["ordinaryPath"] = json!(
                [path, relative]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("/")
            );
            content["revisionId"] = json!("");
            return Some(json!({"content":content}));
        }
        return None;
    }
    let id = r["id"].as_str().unwrap_or("");
    if directory && !id.is_empty() && new.starts_with(&format!("{}/", old.trim_end_matches('/'))) {
        return Some(json!({"ancestorId":id,"ancestorPath":old}));
    }
    let parent = old
        .rsplit_once('/')
        .map(|p| p.0)
        .filter(|s| !s.is_empty())
        .unwrap_or("/");
    let parent_id = r["parentId"].as_str().unwrap_or("");
    if !parent_id.is_empty() {
        if new == parent {
            return Some(json!({"id":parent_id}));
        }
        if new
            .rsplit_once('/')
            .map(|p| p.0)
            .filter(|s| !s.is_empty())
            .unwrap_or("/")
            == parent
        {
            return Some(json!({"ancestorId":parent_id,"ancestorPath":parent}));
        }
    }
    let ancestor = r["ancestorId"].as_str().unwrap_or("");
    let ancestor_path = r["ancestorPath"].as_str().unwrap_or("");
    if !ancestor.is_empty() {
        if new == ancestor_path {
            return Some(json!({"id":ancestor}));
        }
        if new.starts_with(&format!("{}/", ancestor_path.trim_end_matches('/'))) {
            let mut r = r.clone();
            r["id"] = json!("");
            r["parentId"] = json!("");
            return Some(r);
        }
    }
    None
}

#[cfg(test)]
mod tests;

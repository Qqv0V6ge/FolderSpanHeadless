use crate::{
    http_directory::HttpDirectory,
    reply::{PlatformFailure, Reply, ResourceUnavailable},
    session::Session,
    wire::BODY_LIMIT,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::{Mutex as AsyncMutex, mpsc};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Config {
    protocol: String,
    host: String,
    username: String,
    password: String,
    #[serde(default, rename = "pathSeparator")]
    _separator: String,
    #[serde(default, rename = "extras")]
    _extras: Value,
}
impl Drop for Config {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Open {
    callback_id: String,
    config: Config,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PathInput {
    handle: String,
    path: String,
    #[serde(default = "unknown_size")]
    size: i64,
    #[serde(default)]
    reference: Option<Value>,
    #[serde(default, rename = "newPath")]
    _new_path: String,
    #[serde(default, rename = "newReference")]
    _new_reference: Option<Value>,
    #[serde(default, rename = "isDirectory")]
    _is_directory: bool,
}
fn unknown_size() -> i64 {
    -1
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: i64,
    pub created_date: i64,
    pub updated_date: i64,
    pub is_hidden: bool,
    pub is_symbolic_link: bool,
    pub is_symbolic_link_known: bool,
    pub reference: Option<Value>,
}
struct Network {
    client: HttpDirectory,
    cancel: CancellationToken,
}
impl Network {
    async fn list(&self, path: &str) -> Result<Vec<Entry>> {
        tokio::select! {_=self.cancel.cancelled()=>Err(ResourceUnavailable("network connection closed").into()),result=self.client.list(path)=>result}
    }
}
struct Directory {
    entries: std::vec::IntoIter<Entry>,
}
pub type DownloadPart = Result<(Vec<u8>, i64)>;
struct Download {
    output: AsyncMutex<mpsc::Receiver<DownloadPart>>,
    cancel: CancellationToken,
}
fn capabilities() -> Value {
    json!({"read":true,"write":false,"delete":false,"rename":false,"sync":true})
}
pub async fn handle(
    method: &str,
    raw: &str,
    body: Vec<u8>,
    session: &Arc<Session>,
) -> Result<Reply> {
    ensure!(body.len() <= BODY_LIMIT, "network message too large");
    let (path, query) = raw.split_once('?').unwrap_or((raw, ""));
    let operation = path
        .strip_prefix("/api/web-ui/platform/networks")
        .context("invalid network route")?;
    let query = crate::wire::query(query);
    if method == "POST" && operation.is_empty() {
        let input: Open = serde_json::from_slice(&body)?;
        ensure!(
            (1..=128).contains(&input.callback_id.len()),
            "invalid network callback"
        );
        if input.config.protocol != "HttpDirectory" {
            return Ok(Reply::error(
                501,
                "not_implemented",
                "storage protocol is not implemented",
            ));
        }
        let client = HttpDirectory::new(
            &input.config.host,
            &input.config.username,
            &input.config.password,
        )?;
        let cancel = CancellationToken::new();
        let close = cancel.clone();
        let id = session.own_with_close(Network { client, cancel }, move || close.cancel())?;
        return Ok(Reply::json(json!({"id":id})));
    }
    if method == "GET" && operation == "/directories" {
        let id = query.get("handle").context("directory handle required")?;
        let cursor = session.resource::<Mutex<Directory>>(id)?;
        let mut cursor = cursor.lock().unwrap();
        let entries = cursor.entries.by_ref().take(128).collect::<Vec<_>>();
        let finished = cursor.entries.len() == 0;
        drop(cursor);
        if finished {
            session.release(id);
        }
        return Ok(Reply::json(json!({"entries":entries,"finished":finished})));
    }
    if method == "GET" && operation == "/downloads" {
        let transfer = session
            .resource::<Download>(query.get("handle").context("transfer handle required")?)?;
        let mut output = transfer.output.lock().await;
        let next = tokio::select! {biased;_=transfer.cancel.cancelled()=>return Err(ResourceUnavailable("network transfer closed").into()),next=output.recv()=>next};
        let end = next.is_none();
        let (bytes, total) = next.transpose()?.unwrap_or((vec![], 0));
        let mut reply = Reply::bytes(bytes);
        reply
            .headers
            .insert("x-folderspan-end".into(), end.to_string());
        reply
            .headers
            .insert("x-folderspan-size".into(), total.to_string());
        return Ok(reply);
    }
    if method != "POST" {
        return Ok(Reply::error(404, "not_found", "unknown network operation"));
    }
    let input: PathInput = serde_json::from_slice(&body)?;
    let network = session.resource::<Network>(&input.handle)?;
    ensure!(
        !network.cancel.is_cancelled(),
        ResourceUnavailable("network connection closed")
    );
    if operation == "/capabilities" {
        return Ok(Reply::json(capabilities()));
    }
    if matches!(
        operation,
        "/mkdir"
            | "/create"
            | "/delete"
            | "/delete-empty-directory"
            | "/rename"
            | "/move"
            | "/copy"
            | "/upload"
    ) {
        return Err(ResourceUnavailable("storage operation is not permitted").into());
    }
    if operation == "/download" {
        let client = network.client.transfer()?;
        let cancel = CancellationToken::new();
        let stop = cancel.clone();
        let (output, receiver) = mpsc::channel(1);
        let (start, started) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            if started.await.is_err() {
                return;
            }
            let result = tokio::select! {_=stop.cancelled()=>return,result=client.download(&input.path,input.size,&output)=>result};
            if let Err(error) = result {
                let _ = output.send(Err(error)).await;
            }
        });
        let close = cancel.clone();
        let id = session.own_with_wait(
            Download {
                output: AsyncMutex::new(receiver),
                cancel,
            },
            move || close.cancel(),
            task,
        )?;
        let _ = start.send(());
        return Ok(Reply::json(json!({"id":id})));
    }
    match operation {
        "/directories" => {
            let entries = network.list(&input.path).await?;
            let id = session.own(Mutex::new(Directory {
                entries: entries.into_iter(),
            }))?;
            Ok(Reply::json(json!({"id":id})))
        }
        "/stat" => {
            let (parent, name) = input
                .path
                .rsplit_once('/')
                .unwrap_or(("/", input.path.as_str()));
            let entries = network
                .list(if parent.is_empty() { "/" } else { parent })
                .await?;
            let id = input
                .reference
                .as_ref()
                .and_then(|r| r.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let mut entries = entries.into_iter().filter(|e| {
                if id.is_empty() {
                    e.name == name
                } else {
                    e.reference
                        .as_ref()
                        .and_then(|r| r.get("id"))
                        .and_then(Value::as_str)
                        == Some(id)
                }
            });
            let entry = entries.next().ok_or(PlatformFailure)?;
            ensure!(
                entries.next().is_none(),
                ResourceUnavailable("storage entry path is ambiguous")
            );
            Ok(Reply::json(serde_json::to_value(entry)?))
        }
        _ => Ok(Reply::error(404, "not_found", "unknown network operation")),
    }
}

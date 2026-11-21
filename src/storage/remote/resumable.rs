use super::{Client, Network, Session};
use crate::{
    management::reply::{PlatformFailure, Reply, ResourceUnavailable},
    storage::remote::{
        advanced::Path,
        cloud::{Cloud, Status, UploadSession},
    },
};
use anyhow::{Context, Result, ensure};
use std::sync::Arc;
use tokio::sync::{Mutex, oneshot};

struct Upload {
    connection: String,
    value: Arc<Mutex<UploadSession>>,
}
fn cloud(client: &Client) -> Result<&Cloud> {
    match client {
        Client::OfficialCloud(c) => Ok(c),
        _ => Err(PlatformFailure.into()),
    }
}
fn own(session: &Arc<Session>, connection: &str, value: UploadSession) -> Result<Reply> {
    let value = Arc::new(Mutex::new(value));
    let (close, closed) = oneshot::channel::<()>();
    let wait = value.clone();
    let task = tokio::spawn(async move {
        let _ = closed.await;
        let _guard = wait.lock().await;
    });
    let resource = Upload {
        connection: connection.into(),
        value: value.clone(),
    };
    let handle = session.own_with_cleanup(
        resource,
        move || {
            let _ = close.send(());
        },
        task,
    )?;
    let value = value
        .try_lock()
        .expect("new upload is not running")
        .state(&handle);
    Ok(Reply::json(value))
}
pub(super) async fn start(
    session: &Arc<Session>,
    connection: &str,
    path: &Path,
    size: i64,
) -> Result<Reply> {
    let network = session.resource::<Network>(connection)?;
    ensure!(
        !network.cancel.is_cancelled(),
        ResourceUnavailable("network connection closed")
    );
    let value = tokio::select! {
        _=network.cancel.cancelled()=>return Err(ResourceUnavailable("network connection closed").into()),
        value=cloud(&network.client)?.start_upload(path,size)=>value?,
    };
    own(session, connection, value)
}
pub(super) async fn update(
    session: &Arc<Session>,
    handle: &str,
    operation: &str,
    offset: Option<&str>,
    bytes: &[u8],
) -> Result<Reply> {
    let resource = session
        .resource_value(handle)?
        .downcast::<Upload>()
        .map_err(|_| ResourceUnavailable("not an upload handle"))?;
    let offset = if operation == "upload-chunk" {
        Some(offset.context("upload offset required")?.parse::<i64>()?)
    } else {
        None
    };
    let mut value = resource.value.lock().await;
    let network = session.resource::<Network>(&resource.connection)?;
    let cloud = cloud(&network.client)?;
    let operation = async {
        match operation {
            "upload-chunk" => {
                cloud
                    .upload_chunk(&value, offset.context("upload offset required")?, bytes)
                    .await
            }
            "upload-query" => cloud.query_upload(&value).await,
            "upload-finish" => cloud.finish_upload(&value).await,
            "upload-cancel" => {
                cloud.cancel_upload(&value)?;
                let mut next = value.clone();
                next.status = Status::Cancelled;
                Ok(next)
            }
            _ => Err(anyhow::anyhow!("unknown resumable operation")),
        }
    };
    let next = tokio::select! {
        _=network.cancel.cancelled()=>return Err(ResourceUnavailable("network connection closed").into()),
        result=operation=>result?,
    };
    *value = next;
    Ok(Reply::json(value.state(handle)))
}

pub(super) async fn persistence(
    session: &Arc<Session>,
    store: &Arc<crate::storage::accounts::Storage>,
    connection: &str,
    operation: &str,
    task_key: i64,
    reference: &serde_json::Value,
    upload_handle: &str,
) -> Result<Reply> {
    match operation {
        "upload-persistence-save" => {
            let resource = session
                .resource_value(upload_handle)?
                .downcast::<Upload>()
                .map_err(|_| ResourceUnavailable("not an upload handle"))?;
            ensure!(
                resource.connection == connection,
                "Upload session belongs to another connection"
            );
            let value = resource.value.lock().await;
            store.save_upload(task_key, reference, &value)?;
            Ok(Reply::json(true))
        }
        "upload-persistence-load" => {
            let Some(value) = store.load_upload(task_key, reference)? else {
                return Ok(Reply::json(serde_json::Value::Null));
            };
            let network = session.resource::<Network>(connection)?;
            let current = cloud(&network.client)?.query_upload(&value).await?;
            own(session, connection, current)
        }
        "upload-persistence-delete" => {
            store.delete_upload(task_key, reference)?;
            Ok(Reply::json(true))
        }
        _ => Ok(Reply::error(
            404,
            "not_found",
            "unknown storage persistence operation",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    #[tokio::test]
    async fn wrong_upload_kind_precedes_offset_validation_and_close_waits_for_active_writer() {
        let directory = tempfile::tempdir().unwrap();
        let session = Session::new(directory.path()).unwrap();
        let wrong = session.own(7u8).unwrap();
        let error = update(&session, &wrong, "upload-chunk", None, &[])
            .await
            .unwrap_err();
        assert_eq!(Reply::from_error(error).status, 409);
        let error = update(&session, "unknown", "upload-chunk", None, &[])
            .await
            .unwrap_err();
        assert_eq!(Reply::from_error(error).status, 400);
        let value:UploadSession=serde_json::from_value(json!({"backend":"GoogleDrive","target":{"path":"/target"},
            "size":1,"confirmedOffset":0,"status":"UPLOADING","entry":null,"secret":"private-session","binding":"fixture"})).unwrap();
        let reply = own(&session, "fixture-network", value).unwrap();
        assert!(!String::from_utf8_lossy(&reply.body).contains("private-session"));
        let result: Value = serde_json::from_slice(&reply.body).unwrap();
        let handle = result["handle"].as_str().unwrap();
        let other = Session::new(directory.path()).unwrap();
        assert_eq!(
            Reply::from_error(
                update(&other, handle, "upload-query", None, &[])
                    .await
                    .unwrap_err()
            )
            .status,
            400
        );
        let resource = session
            .resource_value(handle)
            .unwrap()
            .downcast::<Upload>()
            .unwrap_or_else(|_| panic!("upload resource"));
        let writer = resource.value.lock().await;
        let close = {
            let session = session.clone();
            tokio::spawn(async move {
                session.close_wait().await;
            })
        };
        tokio::task::yield_now().await;
        assert!(!close.is_finished());
        drop(writer);
        close.await.unwrap();
    }
}

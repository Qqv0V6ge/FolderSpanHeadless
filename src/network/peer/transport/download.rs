use super::{Frame, PAYLOAD_LIMIT, Transport};
use crate::management::reply::ResourceUnavailable;
use anyhow::{Context, Result, ensure};
use prost::Message;
use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicI32, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    sync::{Mutex as AsyncMutex, Notify, oneshot},
};

const NATIVE_REQUEST_START: i32 = 1 << 30;
const MAX_CONTROL: usize = 16 * 1024 * 1024;
const MAX_DOWNLOAD_REPLY: usize = 8 * 1024;
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Message)]
struct Request {
    #[prost(int32, tag = "1")]
    id: i32,
    #[prost(string, tag = "2")]
    method: String,
    #[prost(bytes = "vec", tag = "3")]
    payload: Vec<u8>,
}

#[derive(Message)]
struct Response {
    #[prost(int32, tag = "1")]
    id: i32,
    #[prost(int32, tag = "2")]
    status: i32,
    #[prost(bytes = "vec", tag = "3")]
    payload: Vec<u8>,
}

#[derive(Default)]
pub(super) struct ControlCursor {
    prefix: Vec<u8>,
    remaining: usize,
    body: Vec<u8>,
    capture: bool,
}

impl ControlCursor {
    pub(super) fn receive(
        &mut self,
        mut bytes: &[u8],
        capture: bool,
        mut message: impl FnMut(&[u8]),
    ) -> Result<()> {
        while !bytes.is_empty() {
            if self.remaining == 0 {
                let length = bytes.len().min(4 - self.prefix.len());
                let (prefix, rest) = bytes.split_at(length);
                self.prefix.extend_from_slice(prefix);
                bytes = rest;
                if self.prefix.len() != 4 {
                    return Ok(());
                }
                self.remaining = u32::from_le_bytes(self.prefix.as_slice().try_into()?) as usize;
                ensure!(
                    self.remaining <= MAX_CONTROL,
                    "invalid device control message size"
                );
                self.prefix.clear();
                self.capture = capture && self.remaining <= MAX_DOWNLOAD_REPLY;
            }
            let length = bytes.len().min(self.remaining);
            let (body, rest) = bytes.split_at(length);
            bytes = rest;
            if self.capture {
                self.body.extend_from_slice(body);
            }
            self.remaining -= length;
            if self.remaining == 0 && self.capture {
                message(&self.body);
                self.body.clear();
            }
        }
        Ok(())
    }

    fn at_boundary(&self) -> bool {
        self.remaining == 0 && self.prefix.is_empty()
    }
}

pub(super) struct DownloadTransport {
    next_request: AtomicI32,
    requests: Mutex<HashMap<i32, oneshot::Sender<Response>>>,
    streams: Mutex<HashMap<i32, oneshot::Sender<Frame>>>,
    browser_control: AsyncMutex<ControlCursor>,
    control_boundary: Notify,
}

impl DownloadTransport {
    pub(super) fn new(client: bool) -> Self {
        Self {
            next_request: AtomicI32::new(NATIVE_REQUEST_START + if client { 1 } else { 2 }),
            requests: Mutex::new(HashMap::new()),
            streams: Mutex::new(HashMap::new()),
            browser_control: AsyncMutex::new(ControlCursor::default()),
            control_boundary: Notify::new(),
        }
    }

    pub(super) fn control_response(&self, body: &[u8]) {
        let Some(payload) = body.strip_prefix(&[2]) else {
            return;
        };
        let Ok(response) = Response::decode(payload) else {
            return;
        };
        if let Some(request) = self.requests.lock().unwrap().remove(&response.id) {
            let _ = request.send(response);
        }
    }

    pub(super) fn stream_response(&self, frame: &Frame) -> bool {
        let Some(stream) = self.streams.lock().unwrap().remove(&frame.stream) else {
            return false;
        };
        let _ = stream.send(frame.clone());
        true
    }
}

impl Transport {
    pub(super) async fn browser_control_frame(&self, body: Vec<u8>) -> Result<()> {
        let mut cursor = self.download.browser_control.lock().await;
        cursor.receive(&body, false, |_| {})?;
        self.send(Frame {
            kind: 3,
            stream: 0,
            body,
        })
        .await?;
        if cursor.at_boundary() {
            self.download.control_boundary.notify_waiters();
        }
        Ok(())
    }

    async fn download_control_frame(&self, body: Vec<u8>) -> Result<()> {
        loop {
            let boundary = self.download.control_boundary.notified();
            {
                let cursor = self.download.browser_control.lock().await;
                if cursor.at_boundary() {
                    return self
                        .send(Frame {
                            kind: 3,
                            stream: 0,
                            body,
                        })
                        .await;
                }
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return Err(ResourceUnavailable("device transport closed").into()),
                _ = boundary => {},
            }
        }
    }

    pub(crate) async fn download_rpc(&self, method: &str, payload: Vec<u8>) -> Result<Vec<u8>> {
        self.active()?;
        let id = self
            .download
            .next_request
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(2))
            .map_err(|_| ResourceUnavailable("device download request capacity reached"))?;
        let request = Request {
            id,
            method: method.into(),
            payload,
        };
        let length = request.encoded_len() + 1;
        ensure!(
            length < PAYLOAD_LIMIT - 4,
            "device download request is too large"
        );
        let mut envelope = Vec::with_capacity(4 + length);
        envelope.extend_from_slice(&(length as u32).to_le_bytes());
        envelope.push(1);
        request.encode(&mut envelope)?;
        let (sender, receiver) = oneshot::channel();
        {
            let mut requests = self.download.requests.lock().unwrap();
            requests.retain(|_, response| !response.is_closed());
            ensure!(
                requests.len() < crate::management::session::REQUEST_LIMIT,
                "device download request capacity reached"
            );
            requests.insert(id, sender);
        }
        let request = async {
            self.download_control_frame(envelope).await?;
            let reply = receiver.await.context("device download response closed")?;
            Ok::<_, anyhow::Error>(reply)
        };
        let response = tokio::select! {
            _ = self.cancel.cancelled() => Err(ResourceUnavailable("device transport closed").into()),
            result = tokio::time::timeout(RESPONSE_TIMEOUT, request) =>
                result.context(ResourceUnavailable("device download response timed out")).and_then(|reply| reply),
        }?;
        if matches!(response.status, 1 | 2) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
        }
        ensure!(
            response.status == 0,
            ResourceUnavailable("device rejected download operation")
        );
        Ok(response.payload)
    }

    pub(crate) async fn send_download_stage(
        &self,
        open: Vec<u8>,
        source: &Path,
        size: u64,
    ) -> Result<Vec<u8>> {
        self.active()?;
        let mut file = tokio::fs::File::open(source).await?;
        ensure!(
            file.metadata().await?.len() == size,
            "download stage size changed"
        );
        let stream = {
            let mut state = self.state.lock().unwrap();
            ensure!(
                state.streams.len() < 256 && state.transfers.len() < self.max_transfers,
                ResourceUnavailable("device transfer capacity reached")
            );
            let id = state.next;
            ensure!(id <= i32::MAX - 2, "device stream IDs exhausted");
            state.next += 2;
            state.last = state.last.max(id);
            state.streams.insert(id);
            state.transfers.insert(id, self.cancel.child_token());
            id
        };
        let (sender, receiver) = oneshot::channel();
        self.download.streams.lock().unwrap().insert(stream, sender);
        let mut lifecycle = DownloadStream {
            transport: self,
            stream,
            complete: false,
        };
        self.send(Frame {
            kind: 2,
            stream,
            body: open,
        })
        .await?;
        let mut bytes = vec![0; PAYLOAD_LIMIT];
        let mut remaining = size;
        while remaining > 0 {
            let length = remaining.min(bytes.len() as u64) as usize;
            file.read_exact(&mut bytes[..length]).await?;
            self.data(stream, &bytes[..length]).await?;
            remaining -= length as u64;
        }
        self.send(Frame {
            kind: 4,
            stream,
            body: vec![],
        })
        .await?;
        let reply = tokio::select! {
            _ = self.cancel.cancelled() => return Err(ResourceUnavailable("device transport closed").into()),
            result = tokio::time::timeout(RESPONSE_TIMEOUT, receiver) => result.context(ResourceUnavailable("device did not confirm stage"))??,
        };
        ensure!(
            reply.kind == 4,
            ResourceUnavailable("device refused download stage")
        );
        lifecycle.complete = true;
        Ok(reply.body)
    }
}

struct DownloadStream<'a> {
    transport: &'a Transport,
    stream: i32,
    complete: bool,
}

impl Drop for DownloadStream<'_> {
    fn drop(&mut self) {
        self.transport
            .download
            .streams
            .lock()
            .unwrap()
            .remove(&self.stream);
        self.transport.remove(self.stream, false);
        self.transport.release_transfer(self.stream);
        if !self.complete {
            let _ = self.transport.outgoing.try_send(Frame {
                kind: 5,
                stream: self.stream,
                body: 0i32.to_le_bytes().to_vec(),
            });
        }
    }
}

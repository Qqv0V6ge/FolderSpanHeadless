use super::*;
use crate::{
    management::session::Session,
    network::{
        peer::{devices, transport::Frame},
        tls::Identity,
    },
    runtime::{access::Access, downloads::RemoteDestination},
    storage::files::FilePolicy,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
struct Remote {
    stage: Mutex<Option<Vec<u8>>>,
    final_file: Mutex<Option<Vec<u8>>>,
    replaced: AtomicBool,
    read_only: AtomicBool,
    lose_reply: AtomicBool,
    commits: AtomicUsize,
}

async fn serve(
    mut stream: tokio_rustls::server::TlsStream<tokio::net::TcpStream>,
    remote: Arc<Remote>,
) -> Result<()> {
    let mut stage = None::<(i32, Publication, Vec<u8>)>;
    loop {
        let mut header = [0u8; 9];
        stream.read_exact(&mut header).await?;
        let length = u32::from_le_bytes(header[5..].try_into()?) as usize;
        let mut packet = header.to_vec();
        packet.resize(header.len() + length, 0);
        stream.read_exact(&mut packet[header.len()..]).await?;
        let frame = Frame::decode(&packet)?;
        let outbound = match (frame.kind, frame.stream) {
            (3, 0) => {
                assert_eq!(
                    u32::from_le_bytes(frame.body[..4].try_into()?) as usize,
                    frame.body.len() - 4
                );
                assert_eq!(frame.body[4], 1);
                let request = Request::decode(&frame.body[5..])?;
                assert!(request.id >= 1 << 30);
                let mut status = 0;
                let payload = match request.method.as_str() {
                    "BindDownloadDirectory" => {
                        assert_eq!(
                            PathRequest::decode(request.payload.as_slice())?.path,
                            "/fixture"
                        );
                        if remote.read_only.load(Ordering::SeqCst) {
                            status = 2;
                        }
                        let identity = if remote.replaced.load(Ordering::SeqCst) {
                            "new-directory"
                        } else {
                            "directory"
                        };
                        Directory {
                            identity: identity.into(),
                            separator: "/".into(),
                        }
                        .encode_to_vec()
                    }
                    "DownloadTargetExists" => {
                        let target = DownloadTargetRequest::decode(request.payload.as_slice())?;
                        assert_eq!(target.directory, "/fixture");
                        assert!(matches!(
                            target.file_name.as_str(),
                            "finished.bin" | "finished (1).bin"
                        ));
                        let identity = if remote.replaced.load(Ordering::SeqCst) {
                            "new-directory"
                        } else {
                            "directory"
                        };
                        if target.expected_directory_identity != identity
                            || remote.read_only.load(Ordering::SeqCst)
                        {
                            status = 2;
                        }
                        data(
                            (target.file_name == "finished.bin"
                                && remote.final_file.lock().unwrap().is_some())
                                as u8,
                        )
                    }
                    "PublishDownloadWithIdentity" => {
                        let publication = Publication::decode(request.payload.as_slice())?;
                        assert_eq!(publication.file_identity.as_deref(), Some("stage-file"));
                        assert_eq!(publication.directory_identity.as_deref(), Some("directory"));
                        let mut final_file = remote.final_file.lock().unwrap();
                        assert!(final_file.is_none(), "duplicate publication");
                        *final_file = remote.stage.lock().unwrap().take();
                        remote.commits.fetch_add(1, Ordering::SeqCst);
                        if remote.lose_reply.swap(false, Ordering::SeqCst) {
                            return Ok(());
                        }
                        data(1)
                    }
                    "VerifyDownloadPublication" => {
                        let publication = Publication::decode(request.payload.as_slice())?;
                        assert_eq!(publication.file_identity.as_deref(), Some("stage-file"));
                        if remote.final_file.lock().unwrap().is_some() {
                            data(0)
                        } else if remote.stage.lock().unwrap().is_some() {
                            data(1)
                        } else {
                            data(2)
                        }
                    }
                    _ => anyhow::bail!("unexpected device RPC"),
                };
                let response = Response {
                    id: request.id,
                    status,
                    payload,
                };
                let mut body = Vec::new();
                body.extend_from_slice(&((response.encoded_len() + 1) as u32).to_le_bytes());
                body.push(2);
                response.encode(&mut body)?;
                // Simulate a response whose envelope header is split across frames.
                let rest = body.split_off(3);
                stream
                    .write_all(
                        &Frame {
                            kind: 3,
                            stream: 0,
                            body,
                        }
                        .encode()?,
                    )
                    .await?;
                Some(Frame {
                    kind: 3,
                    stream: 0,
                    body: rest,
                })
            }
            (2, id) => {
                let open = StageOpen::decode(frame.body.as_slice())?;
                assert_eq!(open.kind, "WriteDownloadStage");
                let request = Publication::decode(open.payload.as_slice())?;
                assert_eq!(request.directory, "/fixture");
                assert_eq!(request.directory_identity.as_deref(), Some("directory"));
                assert_eq!(request.file_identity, None);
                assert_eq!(request.size, open.end_offset);
                assert_eq!(request.size, open.file_size);
                stage = Some((id, request, Vec::new()));
                None
            }
            (3, id) => {
                let (stream, _, bytes) = stage.as_mut().unwrap();
                assert_eq!(*stream, id);
                bytes.extend_from_slice(&frame.body);
                Some(Frame {
                    kind: 1,
                    stream: id,
                    body: (frame.body.len() as u32).to_le_bytes().to_vec(),
                })
            }
            (4, id) => {
                let (stream, request, bytes) = stage.take().unwrap();
                assert_eq!(stream, id);
                assert_eq!(bytes.len() as i64, request.size);
                assert_eq!(hex::encode(Sha256::digest(&bytes)), request.sha256);
                *remote.stage.lock().unwrap() = Some(bytes);
                Some(Frame {
                    kind: 4,
                    stream: id,
                    body: StageReply {
                        identity: "stage-file".into(),
                    }
                    .encode_to_vec(),
                })
            }
            _ => anyhow::bail!("unexpected device frame"),
        };
        if let Some(frame) = outbound {
            stream.write_all(&frame.encode()?).await?;
        }
    }
}

fn data(value: u8) -> Vec<u8> {
    RpcResult {
        success: true,
        data: vec![value],
        has_data: true,
    }
    .encode_to_vec()
}

async fn open(session: &Arc<Session>, port: u16, identity: &Identity, pin: bool) -> Result<String> {
    let files = Arc::new(FilePolicy { private: vec![] });
    let response = devices::handle(
        "POST",
        "/api/web-ui/platform/devices/connect",
        serde_json::to_vec(&json!({
            "host":"127.0.0.1", "port":port, "fingerprint":pin.then_some(&identity.fingerprint)
        }))?,
        session,
        identity,
        files.clone(),
    )
    .await?;
    let response = serde_json::from_slice::<Value>(&response.body)?;
    let handle = response["handle"].as_str().unwrap();
    let plan = json!({"sessionWindowBytes":65536,"streamWindowBytes":65536,"maxFileStreams":2});
    let started = devices::handle(
        "POST",
        &format!("/api/web-ui/platform/devices/transport?handle={handle}"),
        serde_json::to_vec(&json!({"sendPlan":plan,"receivePlan":plan,"isClient":true}))?,
        session,
        identity,
        files,
    )
    .await?;
    assert_eq!(started.status, 200);
    Ok(handle.into())
}

#[tokio::test]
async fn device_download_transfers_in_rust_and_rechecks_the_original_peer_after_lost_receipt()
-> Result<()> {
    let root = tempfile::tempdir()?;
    let identity = Identity::load(root.path())?;
    let mut server_tls = (*identity.server).clone();
    server_tls.alpn_protocols = vec![devices::ALPN.to_vec()];
    server_tls.send_tls13_tickets = 0;
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_tls));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let remote = Arc::new(Remote::default());
    let finished = CancellationToken::new();
    let server = tokio::spawn({
        let remote = remote.clone();
        let finished = finished.clone();
        async move {
            // The unpinned client never sends a download frame.
            let (socket, _) = listener.accept().await?;
            let _unpinned = acceptor.accept(socket).await?;
            for _ in 0..2 {
                let (socket, _) = listener.accept().await?;
                let stream = acceptor.accept(socket).await?;
                tokio::select! {
                    _ = finished.cancelled() => break,
                    result = serve(stream, remote.clone()) => result?,
                }
            }
            Ok::<_, anyhow::Error>(())
        }
    });
    let payload: Vec<_> = (0..131_089usize)
        .map(|offset| (offset % 251) as u8)
        .collect();
    let path = root.path().join("stage.bin");
    std::fs::write(&path, &payload)?;
    let file = DownloadFile {
        temporary_name: ".folderspan-download-fixture.part",
        final_name: "finished.bin",
        size: payload.len() as u64,
        sha256: Sha256::digest(&payload).into(),
    };
    let owner = "test-owner".to_string();
    let first = Session::with_access(root.path(), Access::Full, Some(owner.clone()))?;
    let unpinned = open(&first, port, &identity, false).await?;
    assert!(
        DownloadDevice::bind(&first, &unpinned, "/fixture")
            .await
            .is_err()
    );
    first.close();
    let session = Session::with_access(root.path(), Access::Full, Some(owner.clone()))?;
    let handle = open(&session, port, &identity, true).await?;
    let (device, bound) = DownloadDevice::bind(&session, &handle, "/fixture").await?;
    assert!(!device.exists(file.final_name).await?);
    assert!(device.exists("../finished.bin").await.is_err());
    remote.read_only.store(true, Ordering::SeqCst);
    assert!(
        device
            .check_directory()
            .await
            .unwrap_err()
            .is::<std::io::Error>()
    );
    assert!(
        device
            .exists(file.final_name)
            .await
            .unwrap_err()
            .is::<std::io::Error>()
    );
    remote.read_only.store(false, Ordering::SeqCst);
    let stage_id = device.stage(&file, &path).await?;
    assert!(device.verify(&file, &stage_id).await? == DevicePublicationState::Staged);
    remote.lose_reply.store(true, Ordering::SeqCst);
    assert!(device.publish(&file, &stage_id).await.is_err());
    session.close();
    let renewed = Session::with_access(
        root.path(),
        Access::Scoped {
            features: BTreeSet::from([Feature::Devices, Feature::OutboundHttp]),
            directories: vec![],
        },
        Some(owner),
    )?;
    assert!(
        DownloadDevice::bind(&renewed, &handle, "/fixture")
            .await
            .is_err()
    );
    let handle = open(&renewed, port, &identity, true).await?;
    let (original, still_bound) = DownloadDevice::bind(&renewed, &handle, "/fixture").await?;
    assert_eq!(bound, still_bound);
    remote.replaced.store(true, Ordering::SeqCst);
    assert!(
        original
            .exists(file.final_name)
            .await
            .unwrap_err()
            .is::<std::io::Error>()
    );
    let (_, changed) = DownloadDevice::bind(&renewed, &handle, "/fixture").await?;
    assert_ne!(bound, changed);
    remote.replaced.store(false, Ordering::SeqCst);
    let (device, same) = DownloadDevice::bind(&renewed, &handle, "/fixture").await?;
    assert_eq!(bound, same);
    assert!(device.verify(&file, &stage_id).await? == DevicePublicationState::Published);
    assert!(device.exists(file.final_name).await?);
    let available = RemoteDestination::Device(device)
        .available_name(
            "/fixture",
            ["finished.bin", "finished (1).bin"]
                .into_iter()
                .map(str::to_owned),
        )
        .await?;
    assert_eq!(available, "finished (1).bin");
    assert_eq!(remote.commits.load(Ordering::SeqCst), 1);
    assert_eq!(
        remote.final_file.lock().unwrap().as_deref(),
        Some(payload.as_slice())
    );
    finished.cancel();
    tokio::time::timeout(std::time::Duration::from_secs(5), server).await???;
    renewed.close();
    Ok(())
}

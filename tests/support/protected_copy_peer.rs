use anyhow::Result;
use axum::body::{Body, Bytes, to_bytes};
use hyper::{
    Method, Request, Response, StatusCode, body::Incoming, server::conn::http1, service::service_fn,
};
use hyper_util::rt::TokioIo;
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
};
use tokio::{net::TcpListener, task::JoinHandle};
use tokio_rustls::TlsAcceptor;

#[derive(Clone, Copy)]
pub enum Fault {
    Race,
    BeforeCommit,
    LostResponse,
    EmbeddedError,
    RejectAndDeny,
    RaceAndTruncate,
}

#[derive(Clone, Copy)]
pub enum ReadMode {
    Missing,
    Denied,
    Truncated,
}

#[derive(Default)]
pub struct State {
    pub objects: HashMap<String, Bytes>,
    pub faults: HashMap<String, Fault>,
    pub reads: HashMap<String, ReadMode>,
    pub requests: Vec<(String, String)>,
    pub race_body: HashMap<String, Bytes>,
    pub hold_before_commit: Option<std::path::PathBuf>,
    pub deny_missing: bool,
    uploads: HashMap<String, (String, Vec<Bytes>)>,
    next_upload: u64,
}

pub struct Peer {
    pub endpoint: String,
    pub cert: String,
    pub state: Arc<Mutex<State>>,
    task: JoinHandle<()>,
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Peer {
    pub async fn start() -> Result<Self> {
        let rcgen::CertifiedKey { cert, key_pair } =
            rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()])?;
        let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(key_pair.serialize_der()).into(),
        )?;
        let acceptor = TlsAcceptor::from(Arc::new(tls));
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("https://{}", listener.local_addr()?);
        let state = Arc::new(Mutex::new(State::default()));
        let server_state = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                let state = server_state.clone();
                tokio::spawn(async move {
                    if let Ok(stream) = acceptor.accept(stream).await {
                        let _ = http1::Builder::new()
                            .serve_connection(
                                TokioIo::new(stream),
                                service_fn(|r| serve(r, &state)),
                            )
                            .await;
                    }
                });
            }
        });
        Ok(Self {
            endpoint,
            cert: cert.pem(),
            state,
            task,
        })
    }
}

fn response(status: StatusCode, body: impl Into<Body>) -> Response<Body> {
    Response::builder()
        .status(status)
        .body(body.into())
        .unwrap()
}

fn xml_error(status: StatusCode, code: &str) -> Response<Body> {
    response(status, format!("<Error><Code>{code}</Code></Error>"))
}

fn disconnect() -> io::Error {
    io::Error::new(io::ErrorKind::ConnectionAborted, "injected response loss")
}

fn get(state: &State, key: &str) -> Response<Body> {
    match state.reads.get(key) {
        Some(ReadMode::Denied) => xml_error(StatusCode::FORBIDDEN, "AccessDenied"),
        Some(ReadMode::Missing) => xml_error(StatusCode::NOT_FOUND, "NoSuchKey"),
        Some(ReadMode::Truncated) => {
            let chunks = futures_util::stream::iter([
                Ok(Bytes::from_static(b"incomplete")),
                Err(disconnect()),
            ]);
            Response::builder()
                .header("content-length", "4096")
                .body(Body::from_stream(chunks))
                .unwrap()
        }
        None => match state.objects.get(key) {
            Some(bytes) => response(StatusCode::OK, bytes.clone()),
            None if state.deny_missing => xml_error(StatusCode::FORBIDDEN, "AccessDenied"),
            None => xml_error(StatusCode::NOT_FOUND, "NoSuchKey"),
        },
    }
}

async fn serve(request: Request<Incoming>, state: &Mutex<State>) -> io::Result<Response<Body>> {
    let (parts, body) = request.into_parts();
    let key = parts
        .uri
        .path()
        .strip_prefix("/test-bucket/")
        .unwrap_or_default()
        .to_owned();
    if !key.starts_with("pilot/") {
        state
            .lock()
            .unwrap()
            .requests
            .push(("out-of-scope".into(), key));
        return Ok(xml_error(StatusCode::FORBIDDEN, "AccessDenied"));
    }
    let query: HashMap<_, _> =
        url::form_urlencoded::parse(parts.uri.query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
    let upload = query.get("uploadId");
    let operation = match (&parts.method, upload) {
        (&Method::GET, _) => "get",
        (&Method::PUT, Some(_)) => "part",
        (&Method::PUT, None) => "put",
        (&Method::POST, None) if query.contains_key("uploads") => "init",
        (&Method::POST, Some(_)) => "complete",
        (&Method::DELETE, Some(_)) => "abort",
        _ => "unexpected",
    };
    let conditional = parts
        .headers
        .get("if-none-match")
        .is_some_and(|header| header == "*");
    let signed = parts
        .headers
        .get("authorization")
        .and_then(|header| header.to_str().ok())
        .is_some_and(|authorization| {
            authorization.split(',').any(|part| {
                part.contains("SignedHeaders=")
                    && part.split_once('=').is_some_and(|(_, headers)| {
                        headers.split(';').any(|h| h == "if-none-match")
                    })
            })
        });
    let commit = matches!(operation, "put" | "complete");
    if conditional != commit || signed != commit {
        state
            .lock()
            .unwrap()
            .requests
            .push(("bad-condition".into(), key));
        return Ok(xml_error(StatusCode::BAD_REQUEST, "InvalidRequest"));
    }
    let body = to_bytes(Body::new(body), 20 * 1024 * 1024)
        .await
        .map_err(io::Error::other)?;
    let request = {
        let mut state = state.lock().unwrap();
        state.requests.push((operation.into(), key.clone()));
        let marker = state
            .hold_before_commit
            .take_if(|_| commit && !key.contains("/_folderspan-a0-probe/"));
        if let Some(marker) = marker {
            std::fs::write(marker, b"commit reached")?;
            None
        } else {
            Some(respond(&mut state, operation, key, upload, body))
        }
    };
    match request {
        Some(value) => value,
        None => std::future::pending().await,
    }
}

fn respond(
    state: &mut State,
    operation: &str,
    key: String,
    upload: Option<&String>,
    body: Bytes,
) -> io::Result<Response<Body>> {
    Ok(match operation {
        "get" => get(state, &key),
        "init" => {
            state.next_upload += 1;
            let id = state.next_upload.to_string();
            state.uploads.insert(id.clone(), (key, Vec::new()));
            response(
                StatusCode::OK,
                format!(
                    "<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>"
                ),
            )
        }
        "part" => {
            if matches!(state.faults.get(&key), Some(Fault::BeforeCommit)) {
                state.faults.remove(&key);
                return Err(disconnect());
            }
            let (upload_key, parts) = state.uploads.get_mut(upload.unwrap()).unwrap();
            assert_eq!(*upload_key, key);
            parts.push(body);
            Response::builder()
                .header("etag", "\"part\"")
                .body(Body::empty())
                .unwrap()
        }
        "abort" => {
            let removed = state.uploads.remove(upload.unwrap());
            if let Some((upload_key, _)) = removed {
                assert_eq!(upload_key, key);
            }
            response(StatusCode::NO_CONTENT, Body::empty())
        }
        "put" | "complete" => {
            let fault = state.faults.remove(&key);
            match fault {
                Some(Fault::Race | Fault::RejectAndDeny | Fault::RaceAndTruncate) => {
                    let race = state
                        .race_body
                        .remove(&key)
                        .unwrap_or_else(|| Bytes::from_static(b"concurrent content"));
                    state.objects.insert(key.clone(), race);
                    match fault {
                        Some(Fault::RejectAndDeny) => {
                            state.reads.insert(key.clone(), ReadMode::Denied);
                        }
                        Some(Fault::RaceAndTruncate) => {
                            state.reads.insert(key.clone(), ReadMode::Truncated);
                        }
                        _ => {}
                    }
                }
                Some(Fault::EmbeddedError) => {
                    return Ok(xml_error(StatusCode::OK, "InternalError"));
                }
                _ => {}
            }
            if state.objects.contains_key(&key) {
                return Ok(xml_error(
                    StatusCode::PRECONDITION_FAILED,
                    "PreconditionFailed",
                ));
            }
            let bytes = if operation == "complete" {
                let (upload_key, parts) = state.uploads.remove(upload.unwrap()).unwrap();
                assert_eq!(upload_key, key);
                assert!(!parts.is_empty());
                Bytes::from(parts.into_iter().flatten().collect::<Vec<_>>())
            } else {
                body
            };
            state.objects.insert(key, bytes);
            if matches!(fault, Some(Fault::LostResponse)) {
                return Err(disconnect());
            }
            if operation == "complete" {
                response(
                    StatusCode::OK,
                    "<CompleteMultipartUploadResult><ETag>complete</ETag></CompleteMultipartUploadResult>",
                )
            } else {
                response(StatusCode::OK, Body::empty())
            }
        }
        _ => xml_error(StatusCode::BAD_REQUEST, "InvalidRequest"),
    })
}

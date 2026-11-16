use axum::{Router, body::Body, extract::DefaultBodyLimit, response::Response, routing::any};
use folderspan_headless_rust::{
    outbound_http::handle, reply::Reply, session::Session, tls::Identity,
};
use hyper_util::{rt::TokioIo, service::TowerToHyperService};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle};
fn session() -> (tempfile::TempDir, Arc<Session>) {
    let root = tempfile::tempdir().unwrap();
    let s = Session::new(root.path()).unwrap();
    (root, s)
}
async fn command(
    s: &Arc<Session>,
    method: &str,
    path: &str,
    value: Value,
) -> anyhow::Result<Reply> {
    handle(
        method,
        &format!("/api/web-ui/platform/http{path}"),
        serde_json::to_vec(&value)?,
        s,
    )
    .await
}
fn id(reply: Reply) -> String {
    serde_json::from_slice::<Value>(&reply.body).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned()
}
async fn client(s: &Arc<Session>, config: Value) -> String {
    id(command(s, "POST", "/clients", config).await.unwrap())
}
async fn request(
    s: &Arc<Session>,
    client: &str,
    url: &str,
    method: &str,
    length: Option<u64>,
) -> String {
    id(command(s,"POST","/requests",json!({"client":client,"url":url,"method":method,
        "headers":[{"first":"Host","second":"ignored.invalid"},{"first":"X-Probe","second":"yes"}],"contentLength":length})).await.unwrap())
}
async fn metadata(s: &Arc<Session>, id: &str) -> anyhow::Result<Value> {
    let r = handle(
        "GET",
        &format!("/api/web-ui/platform/http/response?handle={id}"),
        vec![],
        s,
    )
    .await?;
    Ok(serde_json::from_slice(&r.body)?)
}
async fn download(s: &Arc<Session>, id: &str) -> anyhow::Result<Vec<u8>> {
    let mut body = vec![];
    loop {
        let r = handle(
            "GET",
            &format!("/api/web-ui/platform/http/download?handle={id}"),
            vec![],
            s,
        )
        .await?;
        assert!(r.body.len() <= 1024 * 1024);
        body.extend(r.body);
        if r.headers["x-folderspan-end"] == "true" {
            return Ok(body);
        }
    }
}
async fn peer(
    tls: Option<Arc<rustls::ServerConfig>>,
    hits: Arc<AtomicUsize>,
) -> (String, JoinHandle<()>) {
    let router = Router::new()
        .fallback(any(move |request: axum::extract::Request| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, Ordering::SeqCst);
                if request.uri().path() == "/redirect" {
                    return Response::builder()
                        .status(307)
                        .header("Location", "/echo")
                        .body(Body::empty())
                        .unwrap();
                }
                let body = axum::body::to_bytes(request.into_body(), 8 * 1024 * 1024)
                    .await
                    .unwrap();
                Response::builder()
                    .header("set-cookie", "one=1")
                    .header("set-cookie", "two=2")
                    .body(Body::from(body))
                    .unwrap()
            }
        }))
        .layer(DefaultBodyLimit::disable());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        if let Some(tls) = tls {
            let acceptor = tokio_rustls::TlsAcceptor::from(tls);
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    incoming=listener.accept()=>{
                        let (stream,_)=incoming.unwrap();let acceptor=acceptor.clone();let service=TowerToHyperService::new(router.clone());
                        connections.spawn(async move{if let Ok(stream)=acceptor.accept(stream).await{
                            let _=hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream),service).await;
                        }});
                    },
                    _=connections.join_next(),if !connections.is_empty()=>{},
                }
            }
        } else {
            axum::serve(listener, router).await.unwrap();
        }
    });
    (address.to_string(), task)
}
#[tokio::test]
async fn bounded_upload_download_metadata_and_redirects_preserve_contract() {
    let (_root, s) = session();
    let hits = Arc::new(AtomicUsize::new(0));
    let (address, server) = peer(None, hits.clone()).await;
    let c = client(&s, json!({})).await;
    let transfer = request(
        &s,
        &c,
        &format!("http://{address}/echo"),
        "POST",
        Some(2 * 1024 * 1024 + 17),
    )
    .await;
    let expected = vec![b'x'; 2 * 1024 * 1024 + 17];
    let bytes = expected.clone();
    let upload = {
        let s = s.clone();
        let transfer = transfer.clone();
        tokio::spawn(async move {
            for part in bytes.chunks(1024 * 1024) {
                handle(
                    "PUT",
                    &format!("/api/web-ui/platform/http/upload?handle={transfer}"),
                    part.to_vec(),
                    &s,
                )
                .await
                .unwrap();
            }
            handle(
                "POST",
                &format!("/api/web-ui/platform/http/upload?handle={transfer}"),
                vec![],
                &s,
            )
            .await
            .unwrap();
        })
    };
    let meta = metadata(&s, &transfer).await.unwrap();
    assert_eq!(meta["status"], 200);
    assert_eq!(
        meta["headers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["first"] == "set-cookie")
            .count(),
        2
    );
    assert_eq!(metadata(&s, &transfer).await.unwrap(), meta);
    assert_eq!(download(&s, &transfer).await.unwrap(), expected);
    upload.await.unwrap();
    let redirect = request(
        &s,
        &c,
        &format!("http://{address}/redirect"),
        "GET",
        Some(0),
    )
    .await;
    assert_eq!(metadata(&s, &redirect).await.unwrap()["status"], 307);
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    s.close();
    server.abort();
    let _ = server.await;
}
#[tokio::test]
async fn capture_and_leaf_pin_are_explicit_and_bad_pin_sends_no_request() {
    let (root, s) = session();
    let identity = Identity::load(root.path()).unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let (address, server) = peer(Some(identity.server.clone()), hits.clone()).await;
    let system = client(&s, json!({})).await;
    let t = request(&s, &system, &format!("https://{address}/"), "GET", Some(0)).await;
    assert_eq!(
        Reply::from_error(metadata(&s, &t).await.unwrap_err()).status,
        500
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    let capture = client(&s, json!({"captureCertificate":true})).await;
    let t = request(&s, &capture, &format!("https://{address}/"), "GET", Some(0)).await;
    assert_eq!(
        metadata(&s, &t).await.unwrap()["fingerprint"],
        identity.fingerprint
    );
    download(&s, &t).await.unwrap();
    let pinned = client(&s, json!({"fingerprint":identity.fingerprint})).await;
    let t = request(&s, &pinned, &format!("https://{address}/"), "GET", Some(0)).await;
    assert_eq!(metadata(&s, &t).await.unwrap()["status"], 200);
    download(&s, &t).await.unwrap();
    let bad = client(&s, json!({"fingerprint":"00".repeat(32)})).await;
    let t = request(&s, &bad, &format!("https://{address}/"), "POST", Some(0)).await;
    assert!(metadata(&s, &t).await.is_err());
    assert_eq!(hits.load(Ordering::SeqCst), 2);
    assert!(
        command(
            &s,
            "POST",
            "/clients",
            json!({"fingerprint":"x","captureCertificate":true})
        )
        .await
        .is_err()
    );
    assert!(command(&s,"POST","/requests",json!({"client":pinned,"url":format!("http://{address}"),"method":"GET","headers":[],"contentLength":0})).await.is_err());
    s.close();
    server.abort();
    let _ = server.await;
}
#[tokio::test]
async fn length_validation_and_release_unblock_pending_readers() {
    let (_root, s) = session();
    let c = client(&s, json!({})).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    // Keep the peer silent after accepting TCP, so response metadata stays pending.
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let _stream = stream;
        std::future::pending::<()>().await;
    });
    let t = request(&s, &c, &format!("http://{address}/"), "POST", Some(3)).await;
    assert!(
        handle(
            "PUT",
            &format!("/api/web-ui/platform/http/upload?handle={t}"),
            b"long".to_vec(),
            &s
        )
        .await
        .is_err()
    );
    handle(
        "PUT",
        &format!("/api/web-ui/platform/http/upload?handle={t}"),
        b"a".to_vec(),
        &s,
    )
    .await
    .unwrap();
    assert!(
        handle(
            "POST",
            &format!("/api/web-ui/platform/http/upload?handle={t}"),
            vec![],
            &s
        )
        .await
        .is_err()
    );
    let reader = {
        let s = s.clone();
        let t = t.clone();
        tokio::spawn(async move { metadata(&s, &t).await })
    };
    s.release(&t);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), reader)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    let t = request(&s, &c, &format!("http://{address}/"), "GET", Some(0)).await;
    s.release(&c);
    assert!(
        tokio::time::timeout(Duration::from_secs(2), metadata(&s, &t))
            .await
            .unwrap()
            .is_err()
    );
    s.close();
    server.abort();
    let _ = server.await;
}
#[tokio::test]
async fn outbound_input_fields_are_not_silently_dropped() {
    let (_root, s) = session();
    let c = client(&s, json!({})).await;
    for value in [
        json!({"client":c,"url":"http://name:secret@127.0.0.1/","method":"GET","headers":[],"contentLength":0}),
        json!({"client":c,"url":"http://127.0.0.1/","method":"GET","headers":[{"first":"X-Probe","second":"a\r\nb"}],"contentLength":0}),
        json!({"client":c,"url":"http://127.0.0.1/","method":"get","headers":[],"contentLength":0}),
        json!({"client":c,"url":"http://127.0.0.1/","method":"GET","headers":[],"contentLength":0,"unknown":true}),
        json!({"client":c,"url":"http://127.0.0.1/","method":"GET","headers":[]}),
    ] {
        assert!(command(&s, "POST", "/requests", value).await.is_err());
    }
    let (_other_root, other) = session();
    assert!(command(&other,"POST","/requests",json!({"client":c,"url":"http://127.0.0.1/","method":"GET","headers":[],"contentLength":0})).await.is_err());
}

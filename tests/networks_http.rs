use axum::{Router, body::Body, extract::Request, response::Response, routing::any};
use folderspan_headless_rust::{networks, reply::Reply, session::Session};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, task::JoinHandle};
struct Peer {
    port: u16,
    hits: Arc<AtomicUsize>,
    task: JoinHandle<()>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
async fn peer(redirect: Option<u16>) -> Peer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = hits.clone();
    let router=Router::new().fallback(any(move|request:Request|{
        let hits=count.clone();async move {
            hits.fetch_add(1,Ordering::SeqCst);
            assert_eq!(request.headers()["authorization"],"Basic YWxpY2U6c2VjcmV0");
            let path=request.uri().path();
            let builder=Response::builder();
            match path {
                "/archive/"=>builder.header("content-type","text/html").body(Body::from(r#"<a href="data">data</a><a href="child/">child</a><a href="data">dup</a><a href="../bad">parent</a><a href="%2Fbad">bad</a><script><a href="fake">fake</a></script>"#)).unwrap(),
                "/archive/child/"=>{
                    let html=(0..300).map(|i|format!("<a href='f{i:03}.txt'>file</a>")).collect::<String>();
                    builder.header("content-type","text/html").body(Body::from(html)).unwrap()
                }
                "/archive/json/"=>builder.header("content-type","application/json").body(Body::from("{}")).unwrap(),
                "/archive/redirect"=>builder.status(307).header("location","/archive/data").body(Body::empty()).unwrap(),
                "/archive/off-origin"=>builder.status(302).header("location",format!("http://127.0.0.1:{}/archive/data",redirect.unwrap())).body(Body::empty()).unwrap(),
                "/archive/off-root"=>builder.status(302).header("location","/outside/data").body(Body::empty()).unwrap(),
                "/archive/cycle-a"=>builder.status(302).header("location","/archive/cycle-b").body(Body::empty()).unwrap(),
                "/archive/cycle-b"=>builder.status(302).header("location","/archive/cycle-a").body(Body::empty()).unwrap(),
                "/archive/slow"=>builder.header("content-length","1").body(Body::from_stream(futures_util::stream::pending::<Result<Vec<u8>,std::io::Error>>())).unwrap(),
                _=>{let data=vec![119u8;2*1024*1024+17];builder.header("content-length",data.len()).body(Body::from(data)).unwrap()}
            }
        }
    }));
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Peer { port, hits, task }
}
fn session() -> (tempfile::TempDir, Arc<Session>) {
    let root = tempfile::tempdir().unwrap();
    let session = Session::new(root.path()).unwrap();
    (root, session)
}
async fn call(s: &Arc<Session>, method: &str, path: &str, value: Value) -> anyhow::Result<Reply> {
    networks::handle(
        None,
        method,
        &format!("/api/web-ui/platform/networks{path}"),
        serde_json::to_vec(&value)?,
        s,
    )
    .await
}
async fn connection(s: &Arc<Session>, p: &Peer) -> String {
    let r=call(s,"POST","",json!({"callbackId":"network","config":{"protocol":"HttpDirectory","host":format!("http://127.0.0.1:{}/archive/",p.port),"username":"alice","password":"secret"}})).await.unwrap();
    serde_json::from_slice::<Value>(&r.body).unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
fn id(reply: Reply) -> String {
    serde_json::from_slice::<Value>(&reply.body).unwrap()["id"]
        .as_str()
        .unwrap()
        .into()
}
#[tokio::test]
async fn directory_stat_pagination_read_only_and_ownership_match_contract() {
    let p = peer(None).await;
    let (_root, s) = session();
    let handle = connection(&s, &p).await;
    let capabilities = call(
        &s,
        "POST",
        "/capabilities",
        json!({"handle":handle,"path":""}),
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&capabilities.body).unwrap(),
        json!({"read":true,"write":false,"delete":false,"rename":false,"sync":true})
    );
    let cursor = id(call(
        &s,
        "POST",
        "/directories",
        json!({"handle":handle,"path":"/"}),
    )
    .await
    .unwrap());
    let page = call(
        &s,
        "GET",
        &format!("/directories?handle={cursor}"),
        Value::Null,
    )
    .await
    .unwrap();
    let page: Value = serde_json::from_slice(&page.body).unwrap();
    assert_eq!(page["entries"].as_array().unwrap().len(), 2);
    assert_eq!(page["entries"][0]["name"], "data");
    assert_eq!(page["finished"], true);
    assert!(
        call(
            &s,
            "GET",
            &format!("/directories?handle={cursor}"),
            Value::Null
        )
        .await
        .is_err()
    );
    let stat = call(
        &s,
        "POST",
        "/stat",
        json!({"handle":handle,"path":"/child/f042.txt"}),
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&stat.body).unwrap()["path"],
        "/child/f042.txt"
    );
    let cursor = id(call(
        &s,
        "POST",
        "/directories",
        json!({"handle":handle,"path":"/child"}),
    )
    .await
    .unwrap());
    for (size, finished) in [(128, false), (128, false), (44, true)] {
        let r = call(
            &s,
            "GET",
            &format!("/directories?handle={cursor}"),
            Value::Null,
        )
        .await
        .unwrap();
        let page: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!(page["entries"].as_array().unwrap().len(), size);
        assert_eq!(page["finished"], finished);
    }
    let before = p.hits.load(Ordering::SeqCst);
    for op in [
        "/mkdir", "/create", "/delete", "/rename", "/move", "/copy", "/upload",
    ] {
        let error = call(
            &s,
            "POST",
            op,
            json!({"handle":handle,"path":"/invalid/../write","newPath":"/target"}),
        )
        .await
        .unwrap_err();
        assert_eq!(Reply::from_error(error).status, 409);
    }
    assert!(
        call(
            &s,
            "POST",
            "/directories",
            json!({"handle":handle,"path":"/../outside"})
        )
        .await
        .is_err()
    );
    assert_eq!(p.hits.load(Ordering::SeqCst), before);
    let (_root2, other) = session();
    assert!(
        call(
            &other,
            "POST",
            "/capabilities",
            json!({"handle":handle,"path":""})
        )
        .await
        .is_err()
    );
    s.close_wait().await;
    other.close_wait().await;
}
#[tokio::test]
async fn download_is_bounded_and_redirects_cannot_export_credentials() {
    let external = peer(None).await;
    let p = peer(Some(external.port)).await;
    let (_root, s) = session();
    let handle = connection(&s, &p).await;
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":handle,"path":"/redirect","size":2*1024*1024+17}),
    )
    .await
    .unwrap());
    s.release_wait(&handle).await;
    let mut data = vec![];
    loop {
        let r = call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null,
        )
        .await
        .unwrap();
        assert!(r.body.len() <= 64 * 1024);
        let end = r.headers["x-folderspan-end"] == "true";
        if !end {
            assert_eq!(
                r.headers["x-folderspan-size"],
                (2 * 1024 * 1024 + 17).to_string()
            );
        }
        data.extend(r.body);
        if end {
            break;
        }
    }
    assert_eq!(data, vec![119; 2 * 1024 * 1024 + 17]);
    s.release_wait(&transfer).await;
    let handle = connection(&s, &p).await;
    for path in ["/off-origin", "/off-root", "/cycle-a"] {
        let transfer = id(call(
            &s,
            "POST",
            "/download",
            json!({"handle":handle,"path":path}),
        )
        .await
        .unwrap());
        let error = call(
            &s,
            "GET",
            &format!("/downloads?handle={transfer}"),
            Value::Null,
        )
        .await
        .unwrap_err();
        assert_eq!(Reply::from_error(error).status, 409);
        s.release_wait(&transfer).await;
    }
    assert_eq!(external.hits.load(Ordering::SeqCst), 0);
    let mismatch = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":handle,"path":"/data","size":99}),
    )
    .await
    .unwrap());
    assert_eq!(
        Reply::from_error(
            call(
                &s,
                "GET",
                &format!("/downloads?handle={mismatch}"),
                Value::Null
            )
            .await
            .unwrap_err()
        )
        .status,
        409
    );
    s.close_wait().await;
}
#[tokio::test]
async fn releasing_download_wakes_reader_and_rejects_non_html_listing() {
    let p = peer(None).await;
    let (_root, s) = session();
    let handle = connection(&s, &p).await;
    assert_eq!(
        Reply::from_error(
            call(
                &s,
                "POST",
                "/directories",
                json!({"handle":handle,"path":"/json"})
            )
            .await
            .unwrap_err()
        )
        .status,
        409
    );
    let transfer = id(call(
        &s,
        "POST",
        "/download",
        json!({"handle":handle,"path":"/slow","size":1}),
    )
    .await
    .unwrap());
    let pending = {
        let s = s.clone();
        let transfer = transfer.clone();
        tokio::spawn(async move {
            call(
                &s,
                "GET",
                &format!("/downloads?handle={transfer}"),
                Value::Null,
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!pending.is_finished());
    s.release_wait(&transfer).await;
    assert!(
        tokio::time::timeout(Duration::from_secs(2), pending)
            .await
            .unwrap()
            .unwrap()
            .is_err()
    );
    s.close_wait().await;
}

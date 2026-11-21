use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use std::sync::Weak;

pub(super) fn checked_broker(value: &str) -> Result<String> {
    let url = Url::parse(value)?;
    ensure!(
        (url.scheme() == "https"
            || url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost")))
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none_or(str::is_empty)
            && url.query().is_none_or(str::is_empty)
            && url.fragment().is_none_or(str::is_empty)
            && !value.chars().any(char::is_control)
            && !value.contains('\\'),
        "Storage authorization requires an HTTPS broker URL"
    );
    Ok(value.trim_end_matches('/').into())
}
pub(super) fn installed_broker() -> Result<Option<String>> {
    #[cfg(feature = "pro")]
    {
        option_env!("FOLDERSPAN_STORAGE_BROKER_URL")
            .map(checked_broker)
            .transpose()
    }
    #[cfg(not(feature = "pro"))]
    {
        Ok(None)
    }
}
fn number(value: &Value, key: &str) -> Result<i64> {
    value
        .get(key)
        .and_then(|n| n.as_i64().or_else(|| n.as_str()?.parse().ok()))
        .context(ResourceUnavailable(
            "invalid storage authorization response",
        ))
}
fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        })
        .collect()
}
impl Storage {
    async fn broker_json(&self, base: &str, operation: &str, body: Value) -> Result<Value> {
        let response = self
            .client
            .post(format!("{}/{operation}", checked_broker(base)?))
            .json(&body)
            .send()
            .await
            .map_err(|_| PlatformFailure)?;
        ensure!(
            !matches!(response.status().as_u16(), 404 | 503),
            ResourceUnavailable("Storage authorization is not configured")
        );
        let ok = response.status().is_success();
        let value = read_json(response, RESPONSE_LIMIT).await?;
        ensure!(
            ok && number(&value, "code")? == 0,
            ResourceUnavailable("Storage authorization request failed")
        );
        value
            .get("data")
            .filter(|v| v.is_object())
            .cloned()
            .context(ResourceUnavailable(
                "invalid storage authorization response",
            ))
    }
    pub(super) async fn revoke_uninstalled(&self, value: &Credential) -> Result<()> {
        if value.kind == Kind::Nextcloud {
            return self.revoke(value).await;
        }
        let mut body = json!({"grant":value.broker_grant});
        if value.kind == Kind::GoogleDrive {
            body["forgetOnly"] = json!(true);
        }
        self.broker_json(&value.broker_url, "revoke", body).await?;
        Ok(())
    }
    /// Returns a current token, serializing refreshes without holding a state lock across I/O.
    pub async fn cloud_token(
        &self,
        protocol: &str,
        account: &str,
        library: &str,
    ) -> Result<String> {
        Kind::protocol(protocol)?.available(self.broker.as_deref())?;
        account_id(account)?;
        let lock = {
            let mut locks = self.refresh_locks.lock().unwrap();
            locks.retain(|_, lock| lock.strong_count() != 0);
            let lock = locks
                .get(account)
                .and_then(Weak::upgrade)
                .unwrap_or_else(|| Arc::new(AsyncMutex::new(())));
            locks.insert(account.into(), Arc::downgrade(&lock));
            lock
        };
        let _guard = lock.lock().await;
        let mut value = self.credential(protocol, "", account, library)?;
        if value.expires_at > now().saturating_add(60_000) {
            ensure!(
                !value.access_token.is_empty(),
                ResourceUnavailable("Storage account requires authorization")
            );
            return Ok(value.access_token.clone());
        }
        ensure!(
            !value.broker_grant.is_empty(),
            ResourceUnavailable("Storage account requires authorization")
        );
        let generation = self.state.lock().unwrap().generations.get(account).cloned();
        let response = self
            .client
            .post(format!("{}/refresh", checked_broker(&value.broker_url)?))
            .json(&json!({"grant":value.broker_grant}))
            .send()
            .await
            .map_err(|_| PlatformFailure)?;
        if response.status() == StatusCode::UNAUTHORIZED {
            let mut state = self.state.lock().unwrap();
            if state.generations.get(account) == generation.as_ref()
                && state.accounts.contains_key(account)
            {
                let mut next = state.clone();
                next.generations.insert(account.into(), random_id(16));
                next.accounts
                    .get_mut(account)
                    .unwrap()
                    .requires_authorization = true;
                self.save(&next)?;
                *state = next;
            }
            return Err(PlatformFailure.into());
        }
        ensure!(
            response.status().is_success(),
            ResourceUnavailable("Storage authorization refresh failed")
        );
        let mut result = read_json(response, RESPONSE_LIMIT).await?;
        ensure!(
            number(&result, "code")? == 0,
            ResourceUnavailable("Storage authorization refresh failed")
        );
        let data = result.get_mut("data").context(ResourceUnavailable(
            "invalid storage authorization response",
        ))?;
        ensure!(
            string(data, "providerAccountId")? == value.provider_account_id,
            ResourceUnavailable("Storage account changed while refreshing")
        );
        let token = Zeroizing::new(take_string(data, "accessToken")?);
        let expiry = number(data, "expiresAt")?;
        ensure!(
            !token.is_empty() && expiry > now(),
            ResourceUnavailable("Storage token refresh returned no usable token")
        );
        value.access_token.zeroize();
        value.access_token = token.to_string();
        value.expires_at = expiry;
        let mut state = self.state.lock().unwrap();
        ensure!(
            state.generations.get(account) == generation.as_ref()
                && state.accounts.contains_key(account),
            ResourceUnavailable("Storage account changed while refreshing")
        );
        let mut next = state.clone();
        next.accounts.insert(account.into(), value.clone());
        self.save(&next)?;
        *state = next;
        Ok(value.access_token.clone())
    }
}
struct Pending {
    store: Arc<Storage>,
    kind: Kind,
    ticket: String,
    verifier: String,
    expires: i64,
    replace: Option<String>,
    sharing: bool,
}
impl Pending {
    fn cancel(&mut self) {
        if self.ticket.is_empty() {
            return;
        }
        let ticket = Zeroizing::new(std::mem::take(&mut self.ticket));
        let verifier = Zeroizing::new(std::mem::take(&mut self.verifier));
        let store = self.store.clone();
        self.store.track_cleanup(tokio::spawn(async move {
            let _ = tokio::time::timeout(Duration::from_secs(3), async {
                store
                    .broker_json(
                        store.broker.as_deref().unwrap(),
                        "cancel",
                        json!({"ticket":*ticket,"verifier":*verifier}),
                    )
                    .await
            })
            .await;
        }));
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel();
        self.verifier.zeroize();
    }
}
pub(super) struct Authorization {
    state: Arc<AsyncMutex<Option<Pending>>>,
    cancel: CancellationToken,
    slot: Arc<Mutex<Option<OwnedSemaphorePermit>>>,
}
pub(super) async fn begin(
    store: &Arc<Storage>,
    request: AuthorizationRequest,
    session: &Arc<Session>,
) -> Result<Value> {
    let broker = store.broker.as_deref().context(ResourceUnavailable(
        "Official storage authorization is available only in the Pro edition",
    ))?;
    let slot = store.pending.clone().try_acquire_owned().map_err(|_| {
        ResourceUnavailable("Too many storage authorizations; cancel an existing one")
    })?;
    let verifier = Zeroizing::new(URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>()));
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut body = json!({"provider":if request.protocol=="GoogleDrive" {"google"} else {"dropbox"},
        "challenge":challenge});
    if !request.permissions.is_empty() {
        body["permissions"] = json!(["SHARING"]);
    }
    let result = store.broker_json(broker, "start", body).await?;
    let expires = number(&result, "expiresAt")?;
    ensure!(
        expires > now() && expires <= now().saturating_add(20 * 60_000),
        "invalid storage authorization expiry"
    );
    let pending = Pending {
        store: store.clone(),
        kind: Kind::protocol(&request.protocol)?,
        ticket: string(&result, "ticket")?,
        verifier: verifier.to_string(),
        expires,
        replace: request.replace_account_id,
        sharing: !request.permissions.is_empty(),
    };
    let login = string(&result, "loginUrl")?;
    let base = Url::parse(broker)?;
    let target = Url::parse(&login)?;
    ensure!(
        base.origin() == target.origin()
            && target.path() == format!("{}/authorize", base.path().trim_end_matches('/')),
        "Authorization URL leaves the configured broker"
    );
    ensure!(
        !pending.sharing
            || strings(&result, "acceptedPermissions")
                .iter()
                .any(|s| s == "SHARING"),
        ResourceUnavailable("Storage authorization permissions were not confirmed")
    );
    let user_code = string(&result, "userCode")?;
    let slot = Arc::new(Mutex::new(Some(slot)));
    let state = Arc::new(AsyncMutex::new(Some(pending)));
    let cancel = CancellationToken::new();
    let resource = Authorization {
        state: state.clone(),
        cancel: cancel.clone(),
        slot: slot.clone(),
    };
    let cleanup_store = store.clone();
    let handle = session.own_with_close(resource, move || {
        cancel.cancel();
        slot.lock().unwrap().take();
        cleanup_store.track_cleanup(tokio::spawn(async move {
            state.lock().await.take();
        }));
    })?;
    Ok(
        json!({"handle":handle,"loginUrl":login,"userCode":user_code,"expiresAt":expires,
        "acceptedPermissions":if request.permissions.is_empty(){json!([])}else{json!(["SHARING"])}}),
    )
}
impl Authorization {
    pub(super) async fn poll(&self, store: &Arc<Storage>) -> Result<Value> {
        tokio::select! {
            biased;
            _=self.cancel.cancelled()=>Err(ResourceUnavailable("Storage authorization cancelled").into()),
            result=self.poll_active(store)=>result,
        }
    }
    async fn poll_active(&self, store: &Arc<Storage>) -> Result<Value> {
        let mut state = self.state.lock().await;
        let pending = state.as_mut().context(ResourceUnavailable(
            "Storage authorization expired or cancelled",
        ))?;
        if now() >= pending.expires {
            state.take();
            self.slot.lock().unwrap().take();
            return Ok(json!({"status":"expired","account":null}));
        }
        let mut result = store
            .broker_json(
                store.broker.as_deref().unwrap(),
                "poll",
                json!({"ticket":pending.ticket,"verifier":pending.verifier}),
            )
            .await?;
        let status = string(&result, "status")?;
        if status != "authorized" {
            if matches!(
                status.as_str(),
                "denied" | "failed" | "cancelled" | "expired"
            ) {
                state.take();
                self.slot.lock().unwrap().take();
            }
            return Ok(json!({"status":status,"account":null}));
        }
        let credential = Credential {
            id: random_id(16),
            kind: pending.kind,
            provider_account_id: string(&result, "providerAccountId")?,
            label: string(&result, "label")?,
            username: String::new(),
            server: String::new(),
            access_token: take_string(&mut result, "accessToken")?,
            expires_at: number(&result, "expiresAt")?,
            broker_url: store.broker.as_ref().unwrap().clone(),
            broker_grant: take_string(&mut result, "grant")?,
            read_only: false,
            library_id: String::new(),
            requires_authorization: false,
        };
        let mut grant = Uninstalled {
            store: store.clone(),
            value: Some(credential),
        };
        let scopes = strings(&result, "grantedScopes");
        let granted = !pending.sharing
            || match pending.kind {
                Kind::GoogleDrive => scopes.iter().any(|s| {
                    matches!(
                        s.as_str(),
                        "https://www.googleapis.com/auth/drive"
                            | "https://www.googleapis.com/auth/drive.file"
                    )
                }),
                Kind::Dropbox => ["sharing.read", "sharing.write"]
                    .iter()
                    .all(|s| scopes.iter().any(|v| v == s)),
                _ => false,
            };
        let operation = (|| {
            ensure!(
                granted,
                ResourceUnavailable("Storage authorization permissions were not confirmed")
            );
            ensure!(
                !self.cancel.is_cancelled(),
                ResourceUnavailable("Storage authorization cancelled")
            );
            store.install(
                grant.value.as_ref().unwrap().clone(),
                pending.replace.as_deref(),
            )
        })();
        match operation {
            Ok(account) => {
                grant.value.take();
                pending.ticket.zeroize();
                pending.ticket.clear();
                state.take();
                self.slot.lock().unwrap().take();
                Ok(json!({"status":"authorized","account":account}))
            }
            Err(error) => {
                if let Some(task) = grant.cleanup() {
                    let _ = task.await;
                }
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json,
        extract::{Path as ApiPath, State},
        http::StatusCode as HttpStatus,
        routing::post,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[derive(Default)]
    struct Broker {
        mode: Mutex<String>,
        challenge: Mutex<String>,
        provider: Mutex<String>,
        refreshes: AtomicUsize,
        cancels: AtomicUsize,
        revokes: AtomicUsize,
        forgets: AtomicUsize,
        polls: AtomicUsize,
    }
    async fn response(
        State(peer): State<Arc<Broker>>,
        ApiPath(operation): ApiPath<String>,
        Json(body): Json<Value>,
    ) -> (HttpStatus, Json<Value>) {
        let mode = peer.mode.lock().unwrap().clone();
        let data = match operation.as_str() {
            "start" => {
                assert!(body.get("verifier").is_none());
                *peer.challenge.lock().unwrap() = string(&body, "challenge").unwrap();
                *peer.provider.lock().unwrap() = string(&body, "provider").unwrap();
                let origin = body.get("origin").and_then(Value::as_str).unwrap_or("");
                assert!(origin.is_empty());
                return (
                    HttpStatus::OK,
                    Json(json!({"code":0,"data":{
                        "ticket":"private-ticket","expiresAt":now()+120_000,"loginUrl":"LOGIN",
                        "userCode":"ABCD","acceptedPermissions":if mode=="unaccepted"{json!([])}else{json!(["SHARING"])}
                    }})),
                );
            }
            "poll" => {
                assert_eq!(body["ticket"], "private-ticket");
                assert_eq!(
                    URL_SAFE_NO_PAD.encode(Sha256::digest(
                        string(&body, "verifier").unwrap().as_bytes()
                    )),
                    *peer.challenge.lock().unwrap()
                );
                peer.polls.fetch_add(1, Ordering::SeqCst);
                if mode == "pending" {
                    json!({"status":"pending"})
                } else if mode == "denied" {
                    json!({"status":"denied"})
                } else {
                    json!({"status":"authorized","providerAccountId":if mode=="other-account"{"other"}else{"alice"},
                        "label":"Alice","accessToken":"private-access","grant":"private-grant","expiresAt":now()+10_000,
                        "grantedScopes":if mode=="missing-scopes"{json!([])}else if *peer.provider.lock().unwrap()=="google" {
                            json!(["https://www.googleapis.com/auth/drive.file"])
                        }else{json!(["sharing.read","sharing.write"])}})
                }
            }
            "refresh" => {
                assert_eq!(body["grant"], "private-grant");
                peer.refreshes.fetch_add(1, Ordering::SeqCst);
                if mode == "delayed-refresh" {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
                if mode == "refresh-unauthorized" {
                    return (HttpStatus::UNAUTHORIZED, Json(json!({})));
                }
                json!({"accessToken":"private-refreshed","expiresAt":now()+120_000,
                    "providerAccountId":if mode=="other-refresh-account"{"other"}else{"alice"}})
            }
            "cancel" => {
                assert_eq!(body["ticket"], "private-ticket");
                peer.cancels.fetch_add(1, Ordering::SeqCst);
                json!({})
            }
            "revoke" => {
                assert_eq!(body["grant"], "private-grant");
                peer.revokes.fetch_add(1, Ordering::SeqCst);
                if body["forgetOnly"] == true {
                    peer.forgets.fetch_add(1, Ordering::SeqCst);
                }
                if mode == "revoke-failed" {
                    return (HttpStatus::SERVICE_UNAVAILABLE, Json(json!({})));
                }
                json!({})
            }
            _ => panic!("unexpected broker operation"),
        };
        (HttpStatus::OK, Json(json!({"code":0,"data":data})))
    }
    struct Peer {
        state: Arc<Broker>,
        url: String,
        task: tokio::task::JoinHandle<()>,
    }
    impl Drop for Peer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }
    impl Peer {
        async fn start() -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/broker", listener.local_addr().unwrap());
            let state = Arc::new(Broker::default());
            let login = format!("{url}/authorize?code=public-code");
            let app = axum::Router::new()
                .route(
                    "/broker/{operation}",
                    post({
                        move |state, path, body| {
                            let login = login.clone();
                            async move {
                                let (status, Json(mut value)) = response(state, path, body).await;
                                if value["data"]["loginUrl"] == "LOGIN" {
                                    value["data"]["loginUrl"] = json!(login);
                                }
                                (status, Json(value))
                            }
                        }
                    }),
                )
                .with_state(state.clone());
            let task = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            Self { state, url, task }
        }
        fn mode(&self, value: &str) {
            *self.state.mode.lock().unwrap() = value.into();
        }
    }
    async fn call(store: &Arc<Storage>, session: &Arc<Session>, op: &str, value: Value) -> Reply {
        super::super::handle(
            "POST",
            &format!("/api/web-ui/platform/storage/{op}"),
            serde_json::to_vec(&value).unwrap(),
            session,
            store,
        )
        .await
        .unwrap_or_else(Reply::from_error)
    }
    fn ok(reply: Reply) -> Value {
        assert_eq!(reply.status, 200, "{reply:?}");
        serde_json::from_slice(&reply.body).unwrap()
    }
    async fn authorize(
        store: &Arc<Storage>,
        session: &Arc<Session>,
        protocol: &str,
        replace: Option<&str>,
        sharing: bool,
    ) -> Value {
        let mut request = json!({"protocol":protocol});
        if let Some(id) = replace {
            request["replaceAccountId"] = json!(id);
        }
        if sharing {
            request["permissions"] = json!(["SHARING"]);
        }
        let start = ok(call(store, session, "start", request).await);
        assert!(!start.to_string().contains("private-"));
        ok(call(store, session, "poll", json!({"handle":start["handle"]})).await)["account"].clone()
    }
    fn store(directory: &Path, peer: &Peer) -> Arc<Storage> {
        let mut store = Storage::load(directory).unwrap();
        Arc::get_mut(&mut store).unwrap().broker = Some(peer.url.clone());
        store
    }
    #[tokio::test]
    async fn pkce_grants_refresh_once_preserve_generation_and_expire_credentials_on_401() {
        let peer = Peer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), &peer);
        let session = Session::new(dir.path()).unwrap();
        let account = authorize(&store, &session, "GoogleDrive", None, false).await;
        let id = account["id"].as_str().unwrap();
        let generation = store.state.lock().unwrap().generations[id].clone();
        let calls = (0..12).map(|_| store.cloud_token("GoogleDrive", id, ""));
        for result in futures_util::future::join_all(calls).await {
            assert_eq!(result.unwrap(), "private-refreshed");
        }
        assert_eq!(peer.state.refreshes.load(Ordering::SeqCst), 1);
        assert_eq!(store.state.lock().unwrap().generations[id], generation);
        assert!(
            !serde_json::to_string(&store.accounts())
                .unwrap()
                .contains("private-")
        );
        let disk = std::fs::read(dir.path().join("storage-accounts.json")).unwrap();
        assert!(!disk.windows(8).any(|v| v == b"private-"));
        {
            let mut state = store.state.lock().unwrap();
            let mut next = state.clone();
            next.accounts.get_mut(id).unwrap().expires_at = 0;
            store.save(&next).unwrap();
            *state = next;
        }
        peer.mode("refresh-unauthorized");
        assert_eq!(
            Reply::from_error(store.cloud_token("GoogleDrive", id, "").await.unwrap_err()).status,
            500
        );
        assert_eq!(store.accounts()[0]["needsAuthorization"], true);
        assert_ne!(store.state.lock().unwrap().generations[id], generation);
        let restored = Storage::load(dir.path()).unwrap();
        assert_eq!(restored.accounts()[0]["needsAuthorization"], true);
        assert!(restored.cloud_token("GoogleDrive", id, "").await.is_err());
        session.close_wait().await;
    }
    #[tokio::test]
    async fn reauthorization_permissions_cleanup_and_local_removal_follow_broker_contract() {
        let peer = Peer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), &peer);
        let session = Session::new(dir.path()).unwrap();
        let account = authorize(&store, &session, "GoogleDrive", None, false).await;
        let id = account["id"].as_str().unwrap();
        for mode in ["missing-scopes", "other-account"] {
            peer.mode(mode);
            let start = ok(call(
                &store,
                &session,
                "start",
                json!({"protocol":"GoogleDrive",
                "replaceAccountId":id,"permissions":["SHARING"]}),
            )
            .await);
            assert_eq!(
                call(&store, &session, "poll", json!({"handle":start["handle"]}))
                    .await
                    .status,
                409
            );
            ok(call(
                &store,
                &session,
                "cancel",
                json!({"handle":start["handle"]}),
            )
            .await);
        }
        assert_eq!(peer.state.revokes.load(Ordering::SeqCst), 2);
        assert_eq!(peer.state.forgets.load(Ordering::SeqCst), 2);
        assert_eq!(store.accounts().len(), 1);
        peer.mode("");
        assert_eq!(
            authorize(&store, &session, "GoogleDrive", Some(id), true).await["id"],
            id
        );
        let dropbox = authorize(&store, &session, "Dropbox", None, false).await;
        authorize(&store, &session, "Dropbox", dropbox["id"].as_str(), true).await;
        let start = ok(call(&store, &session, "start", json!({"protocol":"Dropbox"})).await);
        peer.mode("pending");
        assert_eq!(
            ok(call(&store, &session, "poll", json!({"handle":start["handle"]})).await)["status"],
            "pending"
        );
        ok(call(
            &store,
            &session,
            "cancel",
            json!({"handle":start["handle"]}),
        )
        .await);
        store.finish_cleanup().await;
        assert_eq!(peer.state.cancels.load(Ordering::SeqCst), 3);
        assert_eq!(store.pending.available_permits(), 32);
        peer.mode("revoke-failed");
        assert_eq!(
            call(&store, &session, "remove", json!({"id":id}))
                .await
                .status,
            409
        );
        assert!(!store.accounts().iter().any(|a| a["id"] == id));
        assert_eq!(peer.state.forgets.load(Ordering::SeqCst), 2);
        session.close_wait().await;
        store.finish_cleanup().await;
    }
    #[tokio::test]
    async fn concurrent_refresh_cannot_resurrect_a_removed_account() {
        let peer = Peer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), &peer);
        let session = Session::new(dir.path()).unwrap();
        let account = authorize(&store, &session, "Dropbox", None, false).await;
        let id = account["id"].as_str().unwrap().to_owned();
        peer.mode("delayed-refresh");
        let task = {
            let store = store.clone();
            let id = id.clone();
            tokio::spawn(async move { store.cloud_token("Dropbox", &id, "").await })
        };
        tokio::time::timeout(Duration::from_secs(3), async {
            while peer.state.refreshes.load(Ordering::SeqCst) == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        ok(call(&store, &session, "remove", json!({"id":id})).await);
        assert!(task.await.unwrap().is_err());
        assert!(store.accounts().is_empty());
        assert!(Storage::load(dir.path()).unwrap().accounts().is_empty());
        session.close_wait().await;
    }

    #[tokio::test]
    async fn expiry_permission_rejection_and_session_close_cancel_tickets_and_release_capacity() {
        let peer = Peer::start().await;
        let dir = tempfile::tempdir().unwrap();
        let store = store(dir.path(), &peer);
        let session = Session::new(dir.path()).unwrap();
        let account = authorize(&store, &session, "Dropbox", None, false).await;
        peer.mode("unaccepted");
        assert_eq!(
            call(
                &store,
                &session,
                "start",
                json!({"protocol":"Dropbox",
            "replaceAccountId":account["id"],"permissions":["SHARING"]})
            )
            .await
            .status,
            409
        );
        store.finish_cleanup().await;
        assert_eq!(peer.state.cancels.load(Ordering::SeqCst), 1);
        peer.mode("pending");
        let start = ok(call(&store, &session, "start", json!({"protocol":"Dropbox"})).await);
        let handle = start["handle"].as_str().unwrap();
        let resource = session.resource::<Authorization>(handle).unwrap();
        resource.state.lock().await.as_mut().unwrap().expires = 0;
        assert_eq!(
            ok(call(&store, &session, "poll", json!({"handle":handle})).await)["status"],
            "expired"
        );
        assert!(session.resource_value(handle).is_err());
        drop(resource);
        store.finish_cleanup().await;
        assert_eq!(peer.state.cancels.load(Ordering::SeqCst), 2);
        ok(call(&store, &session, "start", json!({"protocol":"Dropbox"})).await);
        session.close_wait().await;
        store.finish_cleanup().await;
        assert_eq!(peer.state.cancels.load(Ordering::SeqCst), 3);
        assert_eq!(store.pending.available_permits(), 32);
    }

    #[cfg(not(feature = "pro"))]
    #[tokio::test]
    async fn ordinary_edition_gate_precedes_missing_account_validation() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::load(root.path()).unwrap();
        assert_eq!(
            Reply::from_error(store.cloud_token("GoogleDrive", "", "").await.unwrap_err()).status,
            409
        );
        assert_eq!(
            Reply::from_error(store.cloud_token("Dropbox", "", "").await.unwrap_err()).status,
            409
        );
    }
    #[test]
    fn broker_urls_enforce_tls_or_exact_loopback_and_exclude_credentials() {
        for value in [
            "https://broker.test/api/",
            "http://127.0.0.1:123/api",
            "http://[::1]/api",
            "http://localhost/api",
        ] {
            assert!(checked_broker(value).is_ok(), "{value}");
        }
        for value in [
            "http://broker.test",
            "https://user:pass@broker.test",
            "https://broker.test?token=x",
            "https://broker.test#fragment",
            "http://127.0.0.2",
            "http://localhost.evil.test",
            "file:///api",
        ] {
            assert!(checked_broker(value).is_err(), "{value}");
        }
    }
}

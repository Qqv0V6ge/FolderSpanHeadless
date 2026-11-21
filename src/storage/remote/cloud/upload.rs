use super::*;
use crate::storage::remote::advanced::{Availability, Capabilities};
use serde::{Deserialize, Serialize};
use zeroize::Zeroize;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum Status {
    Uploading,
    Completed,
    Expired,
    Uncertain,
    Cancelled,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UploadSession {
    pub backend: String,
    pub target: Path,
    pub size: i64,
    pub confirmed_offset: i64,
    pub status: Status,
    pub entry: Option<Entry>,
    secret: String,
    pub(crate) binding: String,
}
impl Drop for UploadSession {
    fn drop(&mut self) {
        self.secret.zeroize();
    }
}
impl UploadSession {
    pub fn state(&self, handle: &str) -> Value {
        json!({"handle":handle,"target":self.target,"size":self.size,"confirmedOffset":self.confirmed_offset,
            "status":self.status,"entry":self.entry})
    }
}
impl Cloud {
    fn constraints(&self) -> Value {
        json!({"alignment":if self.backend==Backend::Google{256*1024}else{1},
            "maxChunkSize":4*1024*1024,"maxFileSize":if self.backend==Backend::Dropbox{2_199_019_061_248i64}else{i64::MAX}})
    }
    fn validate_size(&self, size: i64) -> Result<()> {
        ensure!(
            size >= 0 && (self.backend != Backend::Dropbox || size <= 2_199_019_061_248),
            "Invalid storage upload length"
        );
        Ok(())
    }
    fn validate_session(&self, session: &UploadSession) -> Result<()> {
        ensure!(
            !self.cancelled.lock().unwrap().contains(&session.secret),
            "Upload session has been cancelled"
        );
        ensure!(
            session.backend == self.backend.protocol() && session.binding == self.binding(),
            "Upload session belongs to another connection"
        );
        ensure!(
            matches!(session.status, Status::Uploading | Status::Uncertain),
            "Upload session is no longer writable"
        );
        ensure!(
            self.writable(),
            anyhow::Error::new(HttpStatus(403)).context(PlatformFailure)
        );
        Ok(())
    }
    pub(crate) async fn advanced_capabilities(&self, path: &Path) -> Result<Capabilities> {
        let root = self.root().await?;
        let selected = match self.resolve(path, &root).await {
            Ok(node) => Some(node),
            Err(error) if error.is::<Missing>() => None,
            Err(error) => return Err(error),
        };
        let item = if let Some(node) = &selected {
            node.clone()
        } else {
            self.upload_target(path).await?.0
        };
        let status = |allowed: bool| {
            if allowed {
                Availability::Available
            } else {
                Availability::PermissionDenied
            }
        };
        let mut caps = Capabilities {
            upload: Some(self.constraints()),
            ..Default::default()
        };
        if self.backend == Backend::Google {
            let meta = self
                .json(
                    Method::GET,
                    self.google_url(
                        &item.id,
                        false,
                        &[("fields", "mimeType,capabilities".into())],
                    )?,
                    None,
                )
                .await?;
            let allowed = |name: &str| boolean(&meta["capabilities"][name]) == Some(true);
            caps.features.insert(
                "RESUMABLE_UPLOAD".into(),
                status(
                    self.writable()
                        && allowed(if selected.is_none() || item.directory {
                            "canAddChildren"
                        } else {
                            "canEdit"
                        }),
                ),
            );
            if selected.is_some() {
                let mime = meta["mimeType"].as_str().unwrap_or("");
                if !item.directory
                    && !item.symbolic_link
                    && !mime.starts_with("application/vnd.google-apps.")
                {
                    let history =
                        status(self.capabilities()["read"] == true && allowed("canReadRevisions"));
                    caps.features.insert("LIST_VERSIONS".into(), history);
                    caps.features.insert("READ_VERSION".into(), history);
                    caps.features.insert(
                        "RESTORE_VERSION".into(),
                        status(
                            self.writable() && allowed("canReadRevisions") && allowed("canEdit"),
                        ),
                    );
                }
                for feature in ["LIST_SHARES", "CREATE_LINK", "INVITE_USER", "REVOKE_SHARE"] {
                    caps.features
                        .insert(feature.into(), status(allowed("canShare")));
                }
            }
            caps.share_roles = vec!["reader".into(), "commenter".into(), "writer".into()];
            caps.share_expiry = true;
        } else {
            let meta = if item.id == "__root__" {
                Value::Null
            } else {
                self.read_json(
                    Method::POST,
                    Self::rpc("get_metadata")?,
                    Some(json!({"path":item.id})),
                )
                .await?
            };
            let write =
                self.writable() && boolean(&meta["sharing_info"]["read_only"]) != Some(true);
            caps.features
                .insert("RESUMABLE_UPLOAD".into(), status(write));
            if selected.is_some() && !item.directory && !item.symbolic_link {
                let read = status(self.capabilities()["read"] == true);
                caps.features.insert("LIST_VERSIONS".into(), read);
                caps.features.insert("READ_VERSION".into(), read);
                caps.features
                    .insert("RESTORE_VERSION".into(), status(write));
                let sharing = Url::parse("https://api.dropboxapi.com/2/sharing/get_file_metadata")?;
                let result=self.read_json(Method::POST,sharing,Some(json!({"file":item.id,"actions":[
                    {".tag":"invite_viewer"},{".tag":"invite_editor"},{".tag":"create_view_link"},{".tag":"unshare"}]}))).await;
                match result {
                    Ok(result) => {
                        ensure!(
                            string(&result, "id")? == item.id,
                            ResourceUnavailable("Dropbox permissions belong to another file")
                        );
                        let allowed = result["permissions"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|p| boolean(&p["allow"]) == Some(true))
                            .filter_map(|p| {
                                p["action"][".tag"]
                                    .as_str()
                                    .or_else(|| p["action"].as_str())
                            })
                            .collect::<HashSet<_>>();
                        if allowed.contains("invite_viewer") || allowed.contains("create_view_link")
                        {
                            caps.share_roles.push("viewer".into());
                        }
                        if allowed.contains("invite_editor") {
                            caps.share_roles.push("editor".into());
                        }
                        caps.features
                            .insert("LIST_SHARES".into(), Availability::Available);
                        caps.features.insert(
                            "CREATE_LINK".into(),
                            status(allowed.contains("create_view_link")),
                        );
                        caps.features.insert(
                            "INVITE_USER".into(),
                            status(
                                allowed.contains("invite_viewer")
                                    || allowed.contains("invite_editor"),
                            ),
                        );
                        caps.features
                            .insert("REVOKE_SHARE".into(), status(allowed.contains("unshare")));
                        caps.share_expiry = true;
                    }
                    Err(error) => {
                        let code = error.downcast_ref::<HttpStatus>().map(|s| s.0);
                        ensure!(matches!(code, Some(401 | 403 | 409)), error);
                        let availability = if code == Some(401) {
                            Availability::AuthorizationRequired
                        } else {
                            Availability::PermissionDenied
                        };
                        for feature in ["LIST_SHARES", "CREATE_LINK", "INVITE_USER", "REVOKE_SHARE"]
                        {
                            caps.features.insert(feature.into(), availability);
                        }
                    }
                }
            }
        }
        Ok(caps)
    }
    fn checked_google_session(secret: &str) -> Result<Url> {
        let url = Url::parse(secret)?;
        ensure!(
            url.scheme() == "https"
                && url.host_str() == Some("www.googleapis.com")
                && url.path().starts_with("/upload/drive/v3/files")
                && url.username().is_empty()
                && url.password().is_none_or(str::is_empty),
            ResourceUnavailable("Google Drive returned an invalid upload session")
        );
        Ok(url)
    }
    pub(super) async fn begin_upload(
        &self,
        parent: &Node,
        name: &str,
        existing: Option<&Node>,
        size: i64,
        target: &Path,
        expected_revision: Option<&str>,
    ) -> Result<UploadSession> {
        self.validate_size(size)?;
        let id = existing.map(|n| n.id.as_str()).unwrap_or("");
        let secret = if self.backend == Backend::Google {
            let metadata = if existing.is_some() {
                json!({})
            } else {
                json!({"name":name,"parents":[parent.id]})
            };
            let response = self
                .request(
                    if existing.is_some() {
                        Method::PATCH
                    } else {
                        Method::POST
                    },
                    self.google_url(
                        id,
                        true,
                        &[
                            ("uploadType", "resumable".into()),
                            (
                                "fields",
                                "id,name,mimeType,size,modifiedTime,parents,trashed".into(),
                            ),
                        ],
                    )?,
                )
                .await?
                .header("X-Upload-Content-Length", size)
                .header("X-Upload-Content-Type", "application/octet-stream")
                .json(&metadata)
                .send()
                .await
                .context(PlatformFailure)?;
            let response = success(response)?;
            let location = response
                .headers()
                .get("location")
                .context(ResourceUnavailable(
                    "Google Drive upload has no session URL",
                ))?
                .to_str()?
                .to_owned();
            Self::checked_google_session(&location)?;
            location
        } else {
            let result = self
                .request(Method::POST, Self::content("upload_session/start")?)
                .await?
                .header("Dropbox-API-Arg", r#"{"close":false}"#)
                .header("Content-Type", "application/octet-stream")
                .body(Vec::new())
                .send()
                .await
                .context(PlatformFailure)?;
            let result = read_json(success(result)?, 8 * 1024 * 1024).await?;
            let commit = json!({"path":if let Some(existing)=existing{existing.id.clone()}else{format!("{}/{}",parent.native_path.trim_end_matches('/'),name)},
                "mode":if let Some(revision)=expected_revision{json!({".tag":"update","update":revision})}else if existing.is_some(){json!("overwrite")}else{json!("add")},
                "autorename":false,"strict_conflict":true});
            json!({"session":string(&result,"session_id")?,"commit":commit}).to_string()
        };
        Ok(UploadSession {
            backend: self.backend.protocol().into(),
            target: Path {
                path: target.path.clone(),
                reference: Some(json!({"id":id,"parentId":parent.id})),
            },
            size,
            confirmed_offset: 0,
            status: Status::Uploading,
            entry: None,
            secret,
            binding: self.binding(),
        })
    }
    pub(crate) async fn start_upload(&self, target: &Path, size: i64) -> Result<UploadSession> {
        self.validate_size(size)?;
        self.advanced_capabilities(target)
            .await?
            .require("RESUMABLE_UPLOAD")?;
        let (parent, name, existing) = self.upload_target(target).await?;
        self.begin_upload(&parent, &name, existing.as_ref(), size, target, None)
            .await
    }
    async fn google_upload(
        &self,
        session: &UploadSession,
        offset: i64,
        bytes: &[u8],
        query: bool,
    ) -> Result<UploadSession> {
        self.validate_session(session)?;
        let url = Self::checked_google_session(&session.secret)?;
        let range = if query || session.size == 0 {
            format!("bytes */{}", session.size)
        } else {
            format!(
                "bytes {offset}-{}/{}",
                offset + bytes.len() as i64 - 1,
                session.size
            )
        };
        let response = self
            .request(Method::PUT, url)
            .await?
            .header("Content-Range", range)
            .header("Content-Type", "application/octet-stream")
            .body(bytes.to_vec())
            .send()
            .await
            .context(PlatformFailure)?;
        let mut next = session.clone();
        match response.status().as_u16() {
            200 | 201 => {
                let value = self.parse(&read_json(response, 8 * 1024 * 1024).await?)?;
                let expected = reference(session.target.reference.as_ref(), "id")?;
                ensure!(
                    expected.is_empty() || value.id == expected,
                    ResourceUnavailable("Google Drive upload changed the target ID")
                );
                ensure!(
                    value.size == session.size,
                    ResourceUnavailable("Google Drive upload returned an unexpected length")
                );
                next.confirmed_offset = session.size;
                next.status = Status::Completed;
                next.entry = Some(self.entry(
                    &value,
                    &session.target.path,
                    Some(&reference(session.target.reference.as_ref(), "parentId")?),
                )?);
            }
            308 => {
                let confirmed = if let Some(header) = response.headers().get("range") {
                    let header = header.to_str()?;
                    let last = header
                        .strip_prefix("bytes=0-")
                        .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                        .and_then(|s| s.parse::<i64>().ok())
                        .context(ResourceUnavailable(
                            "Google Drive returned an invalid upload range",
                        ))?;
                    ensure!(
                        last < session.size,
                        ResourceUnavailable("Google Drive upload range exceeds its length")
                    );
                    last + 1
                } else {
                    0
                };
                ensure!(
                    (0..=session.size).contains(&confirmed),
                    ResourceUnavailable("Google Drive upload offset is invalid")
                );
                next.confirmed_offset = confirmed;
                next.status = Status::Uploading;
            }
            404 | 410 => {
                next.status = if session.status == Status::Uncertain {
                    Status::Uncertain
                } else {
                    Status::Expired
                }
            }
            401 | 403 => {
                return Err(anyhow::Error::new(HttpStatus(response.status().as_u16()))
                    .context(PlatformFailure));
            }
            code => return Err(anyhow::Error::new(HttpStatus(code)).context(PlatformFailure)),
        }
        Ok(next)
    }
    fn session_data(&self, session: &UploadSession) -> Result<Value> {
        self.validate_session(session)?;
        let data: Value = serde_json::from_str(&session.secret)
            .map_err(|_| ResourceUnavailable("invalid Dropbox upload session"))?;
        ensure!(
            data.is_object(),
            ResourceUnavailable("invalid Dropbox upload session")
        );
        Ok(data)
    }
    pub(super) fn parse_file(&self, value: &Value) -> Result<Node> {
        ensure!(
            value.get(".tag").is_none_or(|v| v == "file"),
            ResourceUnavailable("Dropbox returned a non-file upload result")
        );
        let mut value = value.clone();
        value[".tag"] = json!("file");
        let node = self.parse(&value)?;
        ensure!(
            !node.id.trim().is_empty() && node.size >= 0,
            ResourceUnavailable("Dropbox returned an invalid file")
        );
        Ok(node)
    }
    async fn dropbox_append(&self, session: &UploadSession, bytes: &[u8]) -> Result<UploadSession> {
        let data = self.session_data(session)?;
        let argument = json!({"cursor":{"session_id":string(&data,"session")?,"offset":session.confirmed_offset},"close":false});
        let response = self
            .request(Method::POST, Self::content("upload_session/append_v2")?)
            .await?
            .header("Dropbox-API-Arg", dropbox_header(&argument))
            .header("Content-Type", "application/octet-stream")
            .body(bytes.to_vec())
            .send()
            .await
            .context(PlatformFailure)?;
        let mut next = session.clone();
        match response.status().as_u16() {
            200 => {
                next.confirmed_offset += bytes.len() as i64;
                next.status = Status::Uploading;
            }
            409 => {
                let error = read_json(response, 64 * 1024).await?;
                let mut detail = error
                    .get("error")
                    .filter(|v| v.is_object())
                    .context(ResourceUnavailable("Dropbox upload error has no detail"))?;
                if detail[".tag"] == "lookup_failed" {
                    detail = detail
                        .get("lookup_failed")
                        .filter(|v| v.is_object())
                        .context(ResourceUnavailable("Missing Dropbox lookup error"))?;
                }
                match detail[".tag"].as_str() {
                    Some("incorrect_offset") => {
                        let offset = long(detail, "correct_offset").context(
                            ResourceUnavailable("Dropbox upload error has no confirmed offset"),
                        )?;
                        ensure!(
                            (0..=session.size).contains(&offset),
                            ResourceUnavailable("Dropbox upload offset exceeds its length")
                        );
                        next.confirmed_offset = offset;
                        next.status = Status::Uploading;
                    }
                    Some("not_found") => {
                        next.status = if session.status == Status::Uncertain {
                            Status::Uncertain
                        } else {
                            Status::Expired
                        }
                    }
                    Some("closed") => next.status = Status::Uncertain,
                    _ => return Err(anyhow::Error::new(HttpStatus(409)).context(PlatformFailure)),
                }
            }
            401 | 403 => {
                return Err(anyhow::Error::new(HttpStatus(response.status().as_u16()))
                    .context(PlatformFailure));
            }
            code => return Err(anyhow::Error::new(HttpStatus(code)).context(PlatformFailure)),
        }
        Ok(next)
    }
    pub(crate) async fn query_upload(&self, session: &UploadSession) -> Result<UploadSession> {
        if self.backend == Backend::Google {
            self.google_upload(session, session.confirmed_offset, &[], true)
                .await
        } else {
            self.dropbox_append(session, &[]).await
        }
    }
    pub(crate) async fn upload_chunk(
        &self,
        session: &UploadSession,
        offset: i64,
        bytes: &[u8],
    ) -> Result<UploadSession> {
        self.validate_size(session.size)?;
        ensure!(
            (0..=session.size).contains(&offset)
                && bytes.len() <= 4 * 1024 * 1024
                && bytes.len() as i64 <= session.size - offset
                && (!bytes.is_empty() || session.size == 0),
            "Invalid storage upload chunk"
        );
        if self.backend == Backend::Google {
            ensure!(
                offset % (256 * 1024) == 0
                    && (offset + bytes.len() as i64 == session.size
                        || bytes.len() % (256 * 1024) == 0),
                "Storage upload chunk is not aligned"
            );
        }
        ensure!(
            offset == session.confirmed_offset && session.status == Status::Uploading,
            "Upload offset must be confirmed first"
        );
        if self.backend == Backend::Dropbox {
            return self.dropbox_append(session, bytes).await;
        }
        let final_part = offset + bytes.len() as i64 == session.size;
        match self.google_upload(session, offset, bytes, false).await {
            Err(error)
                if final_part
                    && error
                        .downcast_ref::<HttpStatus>()
                        .is_none_or(|s| s.0 >= 500) =>
            {
                // Final transport or validation failure retains the session for a query, never a replay.
                let mut uncertain = session.clone();
                uncertain.status = Status::Uncertain;
                Ok(uncertain)
            }
            result => result,
        }
    }
    pub(crate) async fn finish_upload(&self, session: &UploadSession) -> Result<UploadSession> {
        if session.status == Status::Completed {
            ensure!(
                session.backend == self.backend.protocol() && session.binding == self.binding(),
                "Upload session belongs to another connection"
            );
            return Ok(session.clone());
        }
        if self.backend == Backend::Google {
            return self.query_upload(session).await;
        }
        let data = self.session_data(session)?;
        ensure!(
            session.confirmed_offset == session.size && session.status == Status::Uploading,
            "Dropbox upload must be fully confirmed before commit"
        );
        let argument = json!({"cursor":{"session_id":string(&data,"session")?,"offset":session.confirmed_offset},
            "commit":data.get("commit").context(ResourceUnavailable("Missing Dropbox commit"))?});
        let operation: Result<UploadSession> = async {
            let response = self
                .request(Method::POST, Self::content("upload_session/finish")?)
                .await?
                .header("Dropbox-API-Arg", dropbox_header(&argument))
                .header("Content-Type", "application/octet-stream")
                .body(Vec::new())
                .send()
                .await
                .context(PlatformFailure)?;
            let value = self.parse_file(&read_json(success(response)?, 8 * 1024 * 1024).await?)?;
            let expected = reference(session.target.reference.as_ref(), "id")?;
            ensure!(
                expected.is_empty() || expected == value.id,
                ResourceUnavailable("Dropbox upload changed the target ID")
            );
            ensure!(
                value.size == session.size,
                ResourceUnavailable("Dropbox upload returned an unexpected length")
            );
            let mut next = session.clone();
            next.confirmed_offset = session.size;
            next.status = Status::Completed;
            next.entry = Some(self.entry(
                &value,
                &session.target.path,
                Some(&reference(session.target.reference.as_ref(), "parentId")?),
            )?);
            Ok(next)
        }
        .await;
        match operation {
            Err(error)
                if error
                    .downcast_ref::<HttpStatus>()
                    .is_none_or(|s| s.0 >= 500) =>
            {
                let mut uncertain = session.clone();
                uncertain.status = Status::Uncertain;
                Ok(uncertain)
            }
            result => result,
        }
    }
    pub(crate) fn cancel_upload(&self, session: &UploadSession) -> Result<()> {
        self.validate_session(session)?;
        if self.backend == Backend::Google {
            Self::checked_google_session(&session.secret)?;
        }
        self.cancelled
            .lock()
            .unwrap()
            .insert(session.secret.clone());
        Ok(())
    }
    pub async fn upload(
        &self,
        path: &str,
        size: i64,
        mut input: mpsc::Receiver<Vec<u8>>,
        consumed: Arc<AtomicU64>,
        reference: Option<&Value>,
    ) -> Result<bool> {
        self.validate_size(size)?;
        let target = Path {
            path: path.into(),
            reference: reference.cloned(),
        };
        let (parent, name, existing) = self.upload_target(&target).await?;
        let session = self
            .begin_upload(&parent, &name, existing.as_ref(), size, &target, None)
            .await?;
        let stream =
            futures_util::stream::poll_fn(move |cx| input.poll_recv(cx).map(|part| part.map(Ok)));
        self.upload_session_stream(session, stream, consumed).await
    }
    pub(super) async fn upload_session_stream<S>(
        &self,
        mut session: UploadSession,
        mut input: S,
        consumed: Arc<AtomicU64>,
    ) -> Result<bool>
    where
        S: futures_util::Stream<Item = Result<Vec<u8>>> + Unpin,
    {
        use futures_util::StreamExt;
        let size = session.size;
        let mut pending = Vec::new();
        let mut position = 0;
        let mut loaded = 0i64;
        let mut ended = false;
        if self.backend == Backend::Google && size == 0 {
            session = self.upload_chunk(&session, 0, &[]).await?;
        }
        while session.confirmed_offset < size {
            let mut bytes = Vec::with_capacity(4 * 1024 * 1024);
            while bytes.len() < 4 * 1024 * 1024 && !ended {
                if position == pending.len() {
                    match input.next().await.transpose()? {
                        None => {
                            ensure!(
                                loaded == size,
                                ResourceUnavailable("Storage upload ended early")
                            );
                            ended = true;
                            break;
                        }
                        Some(part) => {
                            ensure!(
                                part.len() as i64 <= size - loaded,
                                ResourceUnavailable("Storage upload length exceeded")
                            );
                            loaded += part.len() as i64;
                            consumed.fetch_add(part.len() as u64, Ordering::Release);
                            pending = part;
                            position = 0;
                            if pending.is_empty() {
                                continue;
                            }
                        }
                    }
                }
                let count = (4 * 1024 * 1024 - bytes.len()).min(pending.len() - position);
                bytes.extend_from_slice(&pending[position..position + count]);
                position += count;
            }
            ensure!(
                !bytes.is_empty(),
                ResourceUnavailable("Storage upload ended early")
            );
            let expected = session.confirmed_offset + bytes.len() as i64;
            session = self
                .upload_chunk(&session, session.confirmed_offset, &bytes)
                .await?;
            if self.backend == Backend::Google {
                ensure!(session.status != Status::Uncertain, PlatformFailure);
            }
            ensure!(
                session.confirmed_offset == expected,
                ResourceUnavailable("Storage upload requires source repositioning")
            );
            ensure!(
                session.status == Status::Uploading || session.status == Status::Completed,
                ResourceUnavailable("Storage upload is incomplete")
            );
        }
        ensure!(
            position == pending.len(),
            ResourceUnavailable("Storage upload length exceeded")
        );
        while let Some(part) = input.next().await.transpose()? {
            ensure!(
                part.is_empty(),
                ResourceUnavailable("Storage upload length exceeded")
            );
        }
        ensure!(
            loaded == size,
            ResourceUnavailable("Storage upload ended early")
        );
        if self.backend == Backend::Dropbox {
            session = self.finish_upload(&session).await?;
        }
        ensure!(session.status == Status::Completed, PlatformFailure);
        Ok(true)
    }
    pub async fn download(
        &self,
        path: &str,
        size: i64,
        output: &mpsc::Sender<DownloadPart>,
        reference: Option<&Value>,
    ) -> Result<()> {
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
            !node.directory && !node.symbolic_link,
            ResourceUnavailable("Storage source is not a regular file")
        );
        let target = if self.backend == Backend::Google {
            self.google_url(&node.id, false, &[("alt", "media".into())])?
        } else {
            Self::content("download")?
        };
        let token = self
            .store
            .cloud_token(
                self.backend.protocol(),
                &self.options.account_id,
                &self.options.library_id,
            )
            .await?;
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert("authorization", format!("Bearer {token}").parse()?);
        if self.backend == Backend::Dropbox {
            headers.insert(
                "Dropbox-API-Arg",
                dropbox_header(&json!({"path":node.id})).parse()?,
            );
        }
        self.read_media(
            &target,
            size,
            &headers,
            output,
            self.backend == Backend::Google,
        )
        .await
    }
    pub(super) async fn read_media(
        &self,
        target: &Url,
        size: i64,
        headers: &reqwest::header::HeaderMap,
        output: &mpsc::Sender<DownloadPart>,
        allow_redirect: bool,
    ) -> Result<()> {
        let mut delivered = false;
        for attempt in 0..3 {
            let result = self
                .read_download(
                    target,
                    size,
                    headers,
                    output,
                    allow_redirect,
                    &mut delivered,
                )
                .await;
            match result {
                Err(error)
                    if self.backend == Backend::Dropbox
                        && !delivered
                        && attempt < 2
                        && retryable(&error) =>
                {
                    tokio::time::sleep(Duration::from_millis(if attempt == 0 { 250 } else { 500 }))
                        .await;
                }
                result => return result,
            }
        }
        unreachable!()
    }
    async fn read_download(
        &self,
        target: &Url,
        size: i64,
        headers: &reqwest::header::HeaderMap,
        output: &mpsc::Sender<DownloadPart>,
        allow_redirect: bool,
        delivered: &mut bool,
    ) -> Result<()> {
        let mut current = target.clone();
        let mut seen = HashSet::new();
        for _ in 0..6 {
            ensure!(
                seen.insert(current.to_string()),
                ResourceUnavailable("Storage redirect cycle")
            );
            let mut request = self.raw_request(
                if self.backend == Backend::Google {
                    Method::GET
                } else {
                    Method::POST
                },
                current.clone(),
            );
            if current.origin() == target.origin() {
                request = request.headers(headers.clone());
            }
            let response = request
                .header("Accept-Encoding", "identity")
                .send()
                .await
                .context(PlatformFailure)?;
            if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                let next = current.join(
                    response
                        .headers()
                        .get("location")
                        .context(ResourceUnavailable("Storage redirect has no destination"))?
                        .to_str()?,
                )?;
                ensure!(
                    allow_redirect
                        && self.backend == Backend::Google
                        && next.scheme() == "https"
                        && (next.origin() == target.origin()
                            || next
                                .host_str()
                                .is_some_and(|h| h.ends_with(".googleusercontent.com")
                                    || h == "drive.usercontent.google.com"))
                        && next.username().is_empty()
                        && next.password().is_none_or(str::is_empty),
                    ResourceUnavailable("Storage redirect leaves the allowed origin or root")
                );
                current = next;
                continue;
            }
            return crate::storage::http::stream_file(response, size, output, delivered).await;
        }
        Err(ResourceUnavailable("Too many storage redirects").into())
    }
}

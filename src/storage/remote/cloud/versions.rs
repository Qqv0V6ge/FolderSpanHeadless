use super::*;
use crate::storage::remote::advanced::Version;

fn optional_string(value: &Value, key: &str) -> Option<String> {
    string(value, key).ok()
}
fn version_time(value: &Value, key: &str) -> Option<i64> {
    optional_string(value, key).map(|s| {
        chrono::DateTime::parse_from_rfc3339(&s)
            .map(|t| t.timestamp_millis())
            .unwrap_or(0)
    })
}
impl Cloud {
    fn google_revision_url(
        &self,
        file: &str,
        revision: Option<&str>,
        parameters: &[(&str, String)],
    ) -> Result<Url> {
        let mut url = Url::parse("https://www.googleapis.com/drive/v3/files")?;
        url.path_segments_mut()
            .unwrap()
            .push(file)
            .push("revisions");
        if let Some(revision) = revision {
            url.path_segments_mut().unwrap().push(revision);
        }
        for (name, value) in parameters {
            url.query_pairs_mut().append_pair(name, value);
        }
        Ok(url)
    }
    fn check_version_binding(&self, version: &Version) -> Result<()> {
        ensure!(
            !version.connection_binding.is_empty() && version.connection_binding == self.binding(),
            "Revision belongs to another storage connection"
        );
        Ok(())
    }
    pub(crate) async fn versions(&self, path: &Path, cursor: Option<&str>) -> Result<Value> {
        if self.backend == Backend::Google {
            let file = self.selected(path, true).await?;
            self.advanced_capabilities(path)
                .await?
                .require("LIST_VERSIONS")?;
            ensure!(
                cursor.is_none_or(|s| (1..=64 * 1024).contains(&s.encode_utf16().count())),
                "Invalid revision cursor"
            );
            let mut params = vec![
                ("pageSize", "1000".into()),
                (
                    "fields",
                    "nextPageToken,revisions(id,size,modifiedTime)".into(),
                ),
            ];
            if let Some(cursor) = cursor {
                params.push(("pageToken", cursor.into()));
            }
            let page = self
                .json(
                    Method::GET,
                    self.google_revision_url(&file.id, None, &params)?,
                    None,
                )
                .await?;
            let exact = Path {
                path: path.path.clone(),
                reference: self.entry(&file, &path.path, None)?.reference,
            };
            let entries = array(&page, "revisions")?
                .iter()
                .map(|v| {
                    Ok(Version {
                        file: exact.clone(),
                        id: string(v, "id")?,
                        size: long(v, "size"),
                        updated_date: version_time(v, "modifiedTime"),
                        connection_binding: self.binding(),
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            return Ok(
                json!({"entries":entries,"nextCursor":optional_string(&page,"nextPageToken")}),
            );
        }
        self.advanced_capabilities(path)
            .await?
            .require("LIST_VERSIONS")?;
        let file = self.selected(path, true).await?;
        ensure!(
            cursor.is_none_or(|s| (1..=4096).contains(&s.encode_utf16().count())
                && !s.chars().any(char::is_control)),
            "Invalid Dropbox revision cursor"
        );
        let mut body = json!({"path":file.id,"mode":{".tag":"id"},"limit":100});
        if let Some(cursor) = cursor {
            body["before_rev"] = json!(cursor);
        }
        let page = self
            .read_json(Method::POST, Self::rpc("list_revisions")?, Some(body))
            .await?;
        let exact = Path {
            path: path.path.clone(),
            reference: self.entry(&file, &path.path, None)?.reference,
        };
        let entries = array(&page, "entries")?
            .iter()
            .map(|v| {
                ensure!(
                    string(v, "id")? == file.id,
                    ResourceUnavailable("Dropbox revision belongs to another file")
                );
                Ok(Version {
                    file: exact.clone(),
                    id: string(v, "rev")?,
                    size: long(v, "size"),
                    updated_date: version_time(v, "server_modified"),
                    connection_binding: self.binding(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let more = boolean(&page["has_more"]).context(ResourceUnavailable(
            "Dropbox revisions have no continuation status",
        ))?;
        let next = if more {
            Some(
                entries
                    .last()
                    .context(ResourceUnavailable(
                        "Dropbox revision page has no continuation",
                    ))?
                    .id
                    .clone(),
            )
        } else {
            None
        };
        ensure!(
            next.as_deref().is_none_or(|s| Some(s) != cursor),
            ResourceUnavailable("Dropbox revision pagination cycle")
        );
        Ok(json!({"entries":entries,"nextCursor":next}))
    }
    async fn revision(&self, version: &Version) -> Result<(Node, Value)> {
        self.check_version_binding(version)?;
        if self.backend == Backend::Google {
            ensure!(
                (1..=4096).contains(&version.id.encode_utf16().count())
                    && !version.id.chars().any(char::is_control),
                "Invalid storage revision"
            );
            let file = self.selected(&version.file, true).await?;
            ensure!(
                reference(version.file.reference.as_ref(), "id")? == file.id,
                "Revision requires the selected stable file ID"
            );
            let meta = self
                .json(
                    Method::GET,
                    self.google_revision_url(
                        &file.id,
                        Some(&version.id),
                        &[("fields", "id,size,keepForever,md5Checksum".into())],
                    )?,
                    None,
                )
                .await?;
            return Ok((file, meta));
        }
        let file = self.selected(&version.file, true).await?;
        ensure!(
            reference(version.file.reference.as_ref(), "id")? == file.id
                && (1..=4096).contains(&version.id.encode_utf16().count())
                && !version.id.chars().any(char::is_control),
            "Revision requires the selected stable Dropbox file ID"
        );
        let meta = self
            .read_json(
                Method::POST,
                Self::rpc("get_metadata")?,
                Some(json!({"path":format!("rev:{}",version.id)})),
            )
            .await?;
        ensure!(
            string(&meta, "id")? == file.id && string(&meta, "rev")? == version.id,
            ResourceUnavailable("Dropbox revision belongs to another file")
        );
        Ok((file, meta))
    }
    pub(crate) async fn read_version(
        &self,
        version: &Version,
        output: &mpsc::Sender<DownloadPart>,
    ) -> Result<()> {
        self.check_version_binding(version)?;
        self.advanced_capabilities(&version.file)
            .await?
            .require("READ_VERSION")?;
        let (file, meta) = self.revision(version).await?;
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
        let url = if self.backend == Backend::Google {
            ensure!(
                boolean(&meta["keepForever"]) == Some(true),
                ResourceUnavailable(
                    "Google Drive requires this revision to be kept forever before downloading"
                )
            );
            self.google_revision_url(&file.id, Some(&version.id), &[("alt", "media".into())])?
        } else {
            headers.insert(
                "Dropbox-API-Arg",
                dropbox_header(&json!({"path":format!("rev:{}",version.id)})).parse()?,
            );
            Self::content("download")?
        };
        self.read_media(
            &url,
            long(&meta, "size").unwrap_or(-1),
            &headers,
            output,
            false,
        )
        .await
    }
    pub(crate) async fn restore_version(
        &self,
        version: &Version,
        confirmed: bool,
    ) -> Result<Entry> {
        self.check_version_binding(version)?;
        ensure!(confirmed, "Confirm restoring the selected storage revision");
        self.advanced_capabilities(&version.file)
            .await?
            .require("RESTORE_VERSION")?;
        let (file, metadata) = self.revision(version).await?;
        let size = long(&metadata, "size")
            .context(ResourceUnavailable("Storage revision size is unknown"))?;
        if self.backend == Backend::Google && boolean(&metadata["keepForever"]) != Some(true) {
            self.json(
                Method::PATCH,
                self.google_revision_url(&file.id, Some(&version.id), &[])?,
                Some(json!({"keepForever":true})),
            )
            .await?;
        }
        let expected_revision = if self.backend == Backend::Dropbox {
            let current = self
                .read_json(
                    Method::POST,
                    Self::rpc("get_metadata")?,
                    Some(json!({"path":file.id})),
                )
                .await?;
            ensure!(
                string(&current, "id")? == file.id,
                ResourceUnavailable("Dropbox restore target changed")
            );
            Some(string(&current, "rev")?)
        } else {
            None
        };
        let (parent, name, existing) = self.upload_target(&version.file).await?;
        if self.backend == Backend::Dropbox {
            ensure!(
                existing.as_ref().is_some_and(|n| n.id == file.id),
                ResourceUnavailable("Dropbox restore target changed")
            );
        }
        let session = self
            .begin_upload(
                &parent,
                &name,
                existing.as_ref(),
                size,
                &version.file,
                expected_revision.as_deref(),
            )
            .await?;
        let (output, mut input) = mpsc::channel(2);
        let stream = futures_util::stream::poll_fn(move |cx| {
            input
                .poll_recv(cx)
                .map(|part| part.map(|part: DownloadPart| part.map(|(bytes, _)| bytes)))
        });
        let producer = async {
            let result = self.read_version(version, &output).await;
            drop(output);
            result
        };
        let consume = self.upload_session_stream(session, stream, Arc::new(AtomicU64::new(0)));
        let (_, written) = tokio::try_join!(producer, consume)?;
        ensure!(written, PlatformFailure);
        if self.backend == Backend::Google {
            let current = self
                .json(
                    Method::GET,
                    self.google_url(
                        &file.id,
                        false,
                        &[(
                            "fields",
                            "id,name,mimeType,size,modifiedTime,parents,trashed,md5Checksum".into(),
                        )],
                    )?,
                    None,
                )
                .await?;
            if let Some(checksum) = optional_string(&metadata, "md5Checksum") {
                ensure!(
                    optional_string(&current, "md5Checksum").as_deref() == Some(&checksum),
                    ResourceUnavailable("Restored Google Drive revision could not be verified")
                );
            }
            self.entry(&self.parse(&current)?, &version.file.path, None)
        } else {
            let current = self
                .read_json(
                    Method::POST,
                    Self::rpc("get_metadata")?,
                    Some(json!({"path":file.id})),
                )
                .await?;
            ensure!(
                string(&current, "id")? == file.id
                    && long(&current, "size") == long(&metadata, "size")
                    && optional_string(&metadata, "content_hash")
                        .is_none_or(|hash| optional_string(&current, "content_hash") == Some(hash)),
                ResourceUnavailable("Dropbox revision restore could not be verified")
            );
            self.entry(&self.parse_file(&current)?, &version.file.path, None)
        }
    }
}

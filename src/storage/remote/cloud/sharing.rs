use super::*;
use crate::storage::remote::advanced::{Share, ShareCompensation, ShareKind, ShareRequest};
use tokio_util::sync::CancellationToken;

fn optional(value: &Value, key: &str) -> Option<String> {
    string(value, key).ok()
}
fn tag(value: &Value) -> Option<String> {
    if value.is_object() {
        optional(value, ".tag")
    } else {
        match value {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }
}
fn recipient_equal(left: Option<&str>, right: Option<&str>) -> bool {
    let (Some(left), Some(right)) = (left, right) else {
        return left == right;
    };
    fn upper(value: char) -> char {
        let mut mapped = value.to_uppercase();
        let first = mapped.next().unwrap();
        if mapped.next().is_none() {
            first
        } else {
            value
        }
    }
    let mut left = left.chars();
    let mut right = right.chars();
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(a), Some(b)) => {
                let a = upper(a);
                let b = upper(b);
                if a != b && a.to_lowercase().next() != b.to_lowercase().next() {
                    return false;
                }
            }
            _ => return false,
        }
    }
}
fn instant(value: i64) -> Result<String> {
    Ok(chrono::DateTime::from_timestamp_millis(value)
        .context("invalid sharing expiry")?
        .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
}
fn optional_time(value: &Value, key: &str) -> Option<i64> {
    optional(value, key).map(|s| {
        chrono::DateTime::parse_from_rfc3339(&s)
            .map(|v| v.timestamp_millis())
            .unwrap_or(0)
    })
}
impl Cloud {
    fn google_permission_url(
        &self,
        file: &str,
        permission: Option<&str>,
        parameters: &[(&str, String)],
    ) -> Result<Url> {
        let mut url = Url::parse("https://www.googleapis.com/drive/v3/files")?;
        url.path_segments_mut()
            .unwrap()
            .push(file)
            .push("permissions");
        if let Some(permission) = permission {
            url.path_segments_mut().unwrap().push(permission);
        }
        url.query_pairs_mut()
            .append_pair("supportsAllDrives", "true");
        for (key, value) in parameters {
            url.query_pairs_mut().append_pair(key, value);
        }
        Ok(url)
    }
    fn sharing(operation: &str) -> Result<Url> {
        Ok(Url::parse(&format!(
            "https://api.dropboxapi.com/2/sharing/{operation}"
        ))?)
    }
    fn exact_path(&self, path: &Path, node: &Node) -> Result<Path> {
        Ok(Path {
            path: path.path.clone(),
            reference: self.entry(node, &path.path, None)?.reference,
        })
    }
    fn google_share(&self, path: &Path, value: &Value, url: Option<String>) -> Result<Share> {
        let kind = if string(value, "type")? == "anyone" {
            ShareKind::Link
        } else {
            ShareKind::Invitation
        };
        let role = string(value, "role")?;
        let mut inherited = false;
        for permission in value["permissionDetails"].as_array().into_iter().flatten() {
            ensure!(
                permission.is_object(),
                ResourceUnavailable("Invalid Google sharing metadata")
            );
            inherited |= boolean(&permission["inherited"]) == Some(true);
        }
        Ok(Share {
            file: path.clone(),
            id: string(value, "id")?,
            kind,
            recipient: if kind == ShareKind::Link {
                None
            } else {
                optional(value, "emailAddress").or_else(|| optional(value, "domain"))
            },
            expires_at: optional_time(value, "expirationTime"),
            url,
            can_revoke: role != "owner" && !inherited,
            role,
            connection_binding: self.binding(),
        })
    }
    fn dropbox_link(&self, path: &Path, file: &str, value: &Value) -> Result<Share> {
        ensure!(
            string(value, "id")? == file,
            ResourceUnavailable("Dropbox link belongs to another file")
        );
        let permissions = value
            .get("link_permissions")
            .filter(|p| p.is_object())
            .context(ResourceUnavailable("Dropbox link permissions are unknown"))?;
        let role = tag(&permissions["link_access_level"])
            .context(ResourceUnavailable("Dropbox link access level is unknown"))?;
        let url = string(value, "url")?;
        Ok(Share {
            file: path.clone(),
            id: url.clone(),
            kind: ShareKind::Link,
            role,
            recipient: None,
            expires_at: optional_time(value, "expires"),
            url: Some(url),
            can_revoke: boolean(&permissions["can_revoke"]) == Some(true),
            connection_binding: self.binding(),
        })
    }
    fn dropbox_member(&self, path: &Path, value: &Value, kind: &str) -> Result<Share> {
        ensure!(
            value.is_object(),
            ResourceUnavailable("Invalid Dropbox member")
        );
        let user = value.get("user").filter(|v| v.is_object());
        let invitee = value.get("invitee").filter(|v| v.is_object());
        let group = value.get("group").filter(|v| v.is_object());
        let email = user
            .and_then(|v| optional(v, "email"))
            .or_else(|| invitee.and_then(|v| optional(v, "email")));
        let selector = match kind {
            "users" => {
                json!({".tag":"dropbox_id","dropbox_id":string(user.context(ResourceUnavailable("Missing Dropbox member"))?,"account_id")?})
            }
            "groups" => {
                json!({".tag":"dropbox_id","dropbox_id":string(group.context(ResourceUnavailable("Missing Dropbox group"))?,"group_id")?})
            }
            _ => {
                json!({".tag":"email","email":email.as_ref().context(ResourceUnavailable("Missing Dropbox invitee"))?})
            }
        };
        let role = tag(&value["access_type"])
            .context(ResourceUnavailable("Dropbox member role is unknown"))?;
        let mut removable = false;
        for permission in value["permissions"].as_array().into_iter().flatten() {
            ensure!(
                permission.is_object(),
                ResourceUnavailable("Invalid Dropbox member permission")
            );
            removable |= tag(&permission["action"]).as_deref() == Some("remove")
                && boolean(&permission["allow"]) == Some(true);
        }
        Ok(Share {
            file: path.clone(),
            id: selector.to_string(),
            kind: ShareKind::Invitation,
            role: role.clone(),
            recipient: email,
            expires_at: None,
            url: None,
            can_revoke: role != "owner" && removable,
            connection_binding: self.binding(),
        })
    }
    pub(crate) async fn shares(&self, path: &Path, cursor: Option<&str>) -> Result<Value> {
        const FIELDS: &str = "id,type,role,emailAddress,domain,expirationTime,permissionDetails";
        if self.backend == Backend::Google {
            let file = self.selected(path, false).await?;
            self.advanced_capabilities(path)
                .await?
                .require("LIST_SHARES")?;
            ensure!(
                cursor.is_none_or(|s| (1..=64 * 1024).contains(&s.encode_utf16().count())),
                "Invalid permission cursor"
            );
            let mut parameters = vec![
                ("pageSize", "100".into()),
                ("fields", format!("nextPageToken,permissions({FIELDS})")),
            ];
            if let Some(cursor) = cursor {
                parameters.push(("pageToken", cursor.into()));
            }
            let page = self
                .json(
                    Method::GET,
                    self.google_permission_url(&file.id, None, &parameters)?,
                    None,
                )
                .await?;
            let exact = self.exact_path(path, &file)?;
            let entries = array(&page, "permissions")?
                .iter()
                .map(|p| self.google_share(&exact, p, None))
                .collect::<Result<Vec<_>>>()?;
            return Ok(json!({"entries":entries,"nextCursor":optional(&page,"nextPageToken")}));
        }
        self.advanced_capabilities(path)
            .await?
            .require("LIST_SHARES")?;
        let file = self.selected(path, true).await?;
        ensure!(
            cursor.is_none_or(|s| (1..=64 * 1024).contains(&s.encode_utf16().count())),
            "Invalid Dropbox sharing cursor"
        );
        let state = cursor
            .map(|s| {
                serde_json::from_str::<Value>(s)
                    .map_err(|_| ResourceUnavailable("Invalid storage response"))
            })
            .transpose()?;
        if let Some(state) = &state {
            ensure!(
                state.is_object(),
                ResourceUnavailable("Invalid storage response")
            );
        }
        let kind = state
            .as_ref()
            .and_then(|s| optional(s, "kind"))
            .unwrap_or_else(|| "links".into());
        let next = state.as_ref().and_then(|s| optional(s, "cursor"));
        let exact = self.exact_path(path, &file)?;
        if kind == "links" {
            let body = if let Some(next) = &next {
                json!({"cursor":next})
            } else {
                json!({"path":file.id,"direct_only":true})
            };
            let page = self
                .read_json(
                    Method::POST,
                    Self::sharing("list_shared_links")?,
                    Some(body),
                )
                .await?;
            let more = boolean(&page["has_more"]).context(ResourceUnavailable(
                "Dropbox sharing page has no continuation status",
            ))?;
            let entries = array(&page, "links")?
                .iter()
                .map(|p| self.dropbox_link(&exact, &file.id, p))
                .collect::<Result<Vec<_>>>()?;
            let next = if more {
                json!({"kind":"links","cursor":string(&page,"cursor")?})
            } else {
                json!({"kind":"members"})
            };
            Ok(json!({"entries":entries,"nextCursor":next.to_string()}))
        } else {
            ensure!(kind == "members", "Invalid Dropbox sharing cursor");
            let (operation, body) = if let Some(next) = &next {
                ("list_file_members/continue", json!({"cursor":next}))
            } else {
                (
                    "list_file_members",
                    json!({"file":file.id,"include_inherited":false,"limit":100,"actions":[{".tag":"remove"}]}),
                )
            };
            let page = self
                .read_json(Method::POST, Self::sharing(operation)?, Some(body))
                .await?;
            let mut entries = Vec::new();
            for kind in ["users", "groups", "invitees"] {
                for member in page[kind].as_array().into_iter().flatten() {
                    entries.push(self.dropbox_member(&exact, member, kind)?);
                }
            }
            let next = optional(&page, "cursor")
                .map(|next| json!({"kind":"members","cursor":next}).to_string());
            Ok(json!({"entries":entries,"nextCursor":next}))
        }
    }
    async fn existing_google_shares(&self, path: &Path) -> Result<Vec<Share>> {
        let mut entries = Vec::new();
        let mut seen = HashSet::new();
        let mut cursor = None::<String>;
        for _ in 0..10_000 {
            let page = self.shares(path, cursor.as_deref()).await?;
            entries.extend(serde_json::from_value::<Vec<Share>>(
                page["entries"].clone(),
            )?);
            let next = optional(&page, "nextCursor");
            let Some(next) = next else { return Ok(entries) };
            ensure!(
                seen.insert(next.clone()),
                ResourceUnavailable("Google Drive sharing pagination cycle")
            );
            cursor = Some(next);
        }
        Err(ResourceUnavailable("Google Drive sharing page limit exceeded").into())
    }
    async fn find_dropbox_share(
        &self,
        path: &Path,
        matches: impl Fn(&Share) -> bool,
    ) -> Result<Option<Share>> {
        let mut cursor = None::<String>;
        let mut seen = HashSet::new();
        for _ in 0..10_000 {
            let page = self.shares(path, cursor.as_deref()).await?;
            for share in serde_json::from_value::<Vec<Share>>(page["entries"].clone())? {
                if matches(&share) {
                    return Ok(Some(share));
                }
            }
            let Some(next) = optional(&page, "nextCursor") else {
                return Ok(None);
            };
            ensure!(
                seen.insert(next.clone()),
                ResourceUnavailable("Dropbox sharing pagination cycle")
            );
            cursor = Some(next);
        }
        Err(ResourceUnavailable("Dropbox sharing page limit exceeded").into())
    }
    async fn google_delete_share(&self, file: &str, permission: &str) -> Result<()> {
        let response = self
            .request(
                Method::DELETE,
                self.google_permission_url(file, Some(permission), &[])?,
            )
            .await?
            .send()
            .await
            .context(PlatformFailure)?;
        success(response)?;
        Ok(())
    }
    async fn remove_dropbox_member(&self, file: &str, member: Value) -> Result<()> {
        let result = self
            .json(
                Method::POST,
                Self::sharing("remove_file_member_2")?,
                Some(json!({"file":file,"member":member})),
            )
            .await?;
        ensure!(
            optional(&result, ".tag").as_deref() == Some("success"),
            ResourceUnavailable("Dropbox did not confirm member removal")
        );
        Ok(())
    }
    pub(crate) async fn create_share(
        &self,
        path: &Path,
        request: &ShareRequest,
        confirmed: bool,
        cancel: &CancellationToken,
    ) -> Result<Share> {
        request.validate()?;
        ensure!(confirmed, "Confirm the selected storage recipient and role");
        let file = self
            .selected(path, self.backend == Backend::Dropbox)
            .await?;
        self.advanced_capabilities(path)
            .await?
            .validate_share(request)?;
        if self.backend == Backend::Google {
            if let Some(expiry) = request.expires_at {
                ensure!(
                    request.kind == ShareKind::Invitation,
                    "Google Drive public links cannot expire"
                );
                let now = crate::storage::accounts::now();
                ensure!(
                    expiry > now && expiry - now <= 365 * 24 * 60 * 60 * 1000,
                    "Google Drive expiry must be within one year"
                );
                ensure!(
                    !file.directory || request.role == "reader",
                    "Google Drive folder expiry requires a reader role"
                );
            }
            let previous = self.existing_google_shares(path).await?;
            ensure!(
                !previous.iter().any(|s| s.kind == request.kind
                    && (request.kind == ShareKind::Link
                        || recipient_equal(s.recipient.as_deref(), request.recipient.as_deref()))),
                "This recipient or link already has access; refresh before changing permissions"
            );
            let mut body = json!({"type":if request.kind==ShareKind::Link{"anyone"}else{"user"},"role":request.role});
            if let Some(recipient) = &request.recipient {
                body["emailAddress"] = json!(recipient);
            }
            if let Some(expiry) = request.expires_at {
                body["expirationTime"] = json!(instant(expiry)?);
            }
            if request.kind == ShareKind::Link {
                body["allowFileDiscovery"] = json!(false);
            }
            let permission = self
                .json(
                    Method::POST,
                    self.google_permission_url(
                        &file.id,
                        None,
                        &[(
                            "fields",
                            "id,type,role,emailAddress,domain,expirationTime,permissionDetails"
                                .into(),
                        )],
                    )?,
                    Some(body),
                )
                .await?;
            let id = string(&permission, "id")?;
            ensure!(
                !id.trim().is_empty(),
                "Google Drive did not identify the created permission"
            );
            let cleanup = if previous.iter().all(|s| s.id != id) {
                let client = self.clone();
                let file_id = file.id.clone();
                let id = id.clone();
                Some(ShareCompensation::new(self.store.clone(), async move {
                    client.google_delete_share(&file_id, &id).await
                }))
            } else {
                None
            };
            let result = async {
                let exact = self.exact_path(path, &file)?;
                let mut result = self.google_share(&exact, &permission, None)?;
                ensure!(
                    result.kind == request.kind
                        && result.role == request.role
                        && result.expires_at == request.expires_at
                        && (request.recipient.is_none()
                            || recipient_equal(
                                result.recipient.as_deref(),
                                request.recipient.as_deref()
                            )),
                    ResourceUnavailable("Google Drive returned different sharing permissions")
                );
                if request.kind == ShareKind::Link {
                    let current = self
                        .json(
                            Method::GET,
                            self.google_url(&file.id, false, &[("fields", "webViewLink".into())])?,
                            None,
                        )
                        .await?;
                    result.url = Some(string(&current, "webViewLink")?);
                }
                ensure!(
                    !cancel.is_cancelled(),
                    ResourceUnavailable("Storage sharing cancelled")
                );
                Ok(result)
            }
            .await;
            return match result {
                Ok(result) => {
                    if let Some(cleanup) = cleanup {
                        cleanup.commit();
                    }
                    Ok(result)
                }
                Err(error) => {
                    if let Some(cleanup) = cleanup {
                        cleanup.rollback().await?;
                    }
                    Err(error)
                }
            };
        }
        if request.kind == ShareKind::Link {
            ensure!(
                request.role == "viewer",
                "Dropbox link access level is unsupported"
            );
            let mut settings = json!({"access":{".tag":"viewer"},"audience":{".tag":"public"},"allow_download":true});
            if let Some(expiry) = request.expires_at {
                settings["expires"] = json!(instant(expiry)?);
            }
            let result = self
                .json(
                    Method::POST,
                    Self::sharing("create_shared_link_with_settings")?,
                    Some(json!({"path":file.id,"settings":settings})),
                )
                .await?;
            ensure!(
                string(&result, "id")? == file.id,
                ResourceUnavailable("Dropbox link belongs to another file")
            );
            let url = string(&result, "url")?;
            ensure!(
                !url.trim().is_empty(),
                "Dropbox did not identify the created link"
            );
            let client = self.clone();
            let cleanup = ShareCompensation::new(self.store.clone(), async move {
                client
                    .empty(
                        Method::POST,
                        Self::sharing("revoke_shared_link")?,
                        Some(json!({"url":url})),
                    )
                    .await
            });
            let operation = (|| {
                let share = self.dropbox_link(&self.exact_path(path, &file)?, &file.id, &result)?;
                let permissions = &result["link_permissions"];
                let audience = tag(&permissions["effective_audience"])
                    .or_else(|| tag(&permissions["resolved_visibility"]));
                ensure!(
                    share.role == request.role
                        && share.expires_at == request.expires_at
                        && audience.as_deref() == Some("public"),
                    ResourceUnavailable("Dropbox returned different link permissions")
                );
                ensure!(
                    !cancel.is_cancelled(),
                    ResourceUnavailable("Storage sharing cancelled")
                );
                Ok(share)
            })();
            return match operation {
                Ok(share) => {
                    cleanup.commit();
                    Ok(share)
                }
                Err(error) => {
                    cleanup.rollback().await?;
                    Err(error)
                }
            };
        }
        ensure!(
            request.expires_at.is_none(),
            "Dropbox invitations do not support expiry"
        );
        ensure!(
            self.find_dropbox_share(path, |s| s.kind == ShareKind::Invitation
                && recipient_equal(s.recipient.as_deref(), request.recipient.as_deref()))
                .await?
                .is_none(),
            "This recipient already has access; refresh before changing permissions"
        );
        let recipient = request
            .recipient
            .as_ref()
            .context("sharing recipient required")?;
        let result=self.json(Method::POST,Self::sharing("add_file_member")?,Some(json!({"file":file.id,
            "quiet":false,"members":[{".tag":"email","email":recipient}],"access_level":{".tag":request.role}}))).await?;
        let result = result
            .as_array()
            .filter(|a| a.len() == 1)
            .and_then(|a| a[0].get("result"))
            .filter(|v| v.is_object())
            .context(ResourceUnavailable(
                "Dropbox invitation result is ambiguous",
            ))?;
        ensure!(
            optional(result, ".tag").as_deref() == Some("success"),
            ResourceUnavailable("Dropbox did not confirm the invitation")
        );
        let client = self.clone();
        let file_id = file.id.clone();
        let recipient = recipient.clone();
        let cleanup = ShareCompensation::new(self.store.clone(), async move {
            client
                .remove_dropbox_member(&file_id, json!({".tag":"email","email":recipient}))
                .await
        });
        let operation = async {
            ensure!(
                tag(&result["success"]).as_deref() == Some(&request.role),
                ResourceUnavailable("Dropbox did not confirm the requested invitation role")
            );
            let verified = self
                .find_dropbox_share(path, |s| {
                    s.kind == ShareKind::Invitation
                        && recipient_equal(s.recipient.as_deref(), request.recipient.as_deref())
                        && s.role == request.role
                })
                .await?
                .context(ResourceUnavailable(
                    "Dropbox invitation could not be verified",
                ))?;
            ensure!(
                !cancel.is_cancelled(),
                ResourceUnavailable("Storage sharing cancelled")
            );
            Ok(verified)
        }
        .await;
        match operation {
            Ok(share) => {
                cleanup.commit();
                Ok(share)
            }
            Err(error) => {
                cleanup.rollback().await?;
                Err(error)
            }
        }
    }
    pub(crate) async fn revoke_share(&self, share: &Share) -> Result<()> {
        ensure!(
            !share.connection_binding.is_empty() && share.connection_binding == self.binding(),
            "Share belongs to another storage connection"
        );
        ensure!(
            share.can_revoke,
            "This storage permission cannot be revoked directly"
        );
        let file = self
            .selected(&share.file, self.backend == Backend::Dropbox)
            .await?;
        ensure!(
            reference(share.file.reference.as_ref(), "id")? == file.id,
            "Share requires the selected stable file ID"
        );
        self.advanced_capabilities(&share.file)
            .await?
            .require("REVOKE_SHARE")?;
        if self.backend == Backend::Google {
            let current = self
                .json(
                    Method::GET,
                    self.google_permission_url(
                        &file.id,
                        Some(&share.id),
                        &[(
                            "fields",
                            "id,type,role,emailAddress,domain,expirationTime,permissionDetails"
                                .into(),
                        )],
                    )?,
                    None,
                )
                .await?;
            let current = self.google_share(&share.file, &current, None)?;
            ensure!(
                current.can_revoke && current.kind == share.kind && current.role == share.role,
                "Storage share has changed; refresh before revoking"
            );
            self.google_delete_share(&file.id, &share.id).await?;
            return match self
                .json(
                    Method::GET,
                    self.google_permission_url(&file.id, Some(&share.id), &[])?,
                    None,
                )
                .await
            {
                Ok(_) => Err(
                    ResourceUnavailable("Storage share revocation could not be verified").into(),
                ),
                Err(error)
                    if error
                        .downcast_ref::<HttpStatus>()
                        .is_some_and(|s| s.0 == 404) =>
                {
                    Ok(())
                }
                Err(error) => Err(error),
            };
        }
        let current = self
            .find_dropbox_share(&share.file, |s| s.id == share.id && s.kind == share.kind)
            .await?
            .context(ResourceUnavailable("Dropbox share no longer exists"))?;
        ensure!(
            current.can_revoke && current.role == share.role,
            "Dropbox share has changed; refresh before revoking"
        );
        if share.kind == ShareKind::Link {
            self.empty(
                Method::POST,
                Self::sharing("revoke_shared_link")?,
                Some(json!({"url":current.id})),
            )
            .await?;
        } else {
            let member: Value = serde_json::from_str(&current.id)
                .map_err(|_| ResourceUnavailable("Invalid storage response"))?;
            self.remove_dropbox_member(&file.id, member).await?;
        }
        ensure!(
            self.find_dropbox_share(&share.file, |s| s.id == share.id && s.kind == share.kind)
                .await?
                .is_none(),
            ResourceUnavailable("Dropbox share revocation could not be verified")
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recipient_matching_preserves_simple_unicode_case_without_normalizing_different_names() {
        for (left, right) in [
            ("Guest@x", "guest@X"),
            ("Δ@x", "δ@x"),
            ("İ@x", "i@x"),
            ("ß@x", "ẞ@x"),
        ] {
            assert!(recipient_equal(Some(left), Some(right)), "{left} {right}");
        }
        assert!(!recipient_equal(Some("ß@x"), Some("SS@x")));
        assert!(!recipient_equal(None, Some("")));
        assert!(recipient_equal(None, None));
    }
}

use super::*;
use crate::storage::remote::{advanced::validate_upload_reference, cloud::UploadSession};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Record {
    task_key: i64,
    reference: Value,
    session: UploadSession,
}
fn normalized_path(path: &crate::storage::remote::advanced::Path) -> Value {
    json!({"path":path.path,"reference":crate::storage::remote::reference_defaults(path.reference.as_ref().unwrap_or(&Value::Null))})
}
fn normalized_reference(value: &Value) -> Value {
    let mut result = value.clone();
    result["schemaVersion"] = json!(1);
    result["confirmedOffset"] = json!(0);
    result["expiresAt"] = json!(0);
    for endpoint in ["source", "target"] {
        let value = &mut result[endpoint];
        for (key, default) in [
            ("protocol", json!("Local")),
            ("protocolId", json!("")),
            ("path", json!("")),
        ] {
            if value.get(key).is_none() {
                value[key] = default;
            }
        }
        value["storageReference"] = crate::storage::remote::reference_defaults(
            value.get("storageReference").unwrap_or(&Value::Null),
        );
    }
    result
}
fn validate(value: &Value, size: i64) -> Result<()> {
    validate_upload_reference(value)?;
    ensure!(
        value
            .get("confirmedOffset")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            <= size,
        "Invalid upload session progress"
    );
    Ok(())
}
fn require_binding(record: &Record, task_key: i64, reference: &Value) -> Result<()> {
    ensure!(
        record.task_key == task_key
            && normalized_reference(&record.reference) == normalized_reference(reference),
        ResourceUnavailable("Upload session identity changed")
    );
    Ok(())
}
fn load_locked(state: &State, task_key: i64, reference: &Value) -> Result<Option<UploadSession>> {
    let id = reference["sessionId"].as_str().unwrap();
    let Some(record) = state.uploads.get(id) else {
        return Ok(None);
    };
    validate(reference, record.session.size)?;
    require_binding(record, task_key, reference)?;
    ensure!(
        record.session.size >= 0
            && (0..=record.session.size).contains(&record.session.confirmed_offset),
        ResourceUnavailable("Invalid protected upload session")
    );
    Ok(Some(record.session.clone()))
}
impl Storage {
    pub(crate) fn content_has_uncertain_task(&self, task_key: i64) -> Result<bool> {
        let owner = self.upload_owner()?;
        let state = self.state.lock().unwrap();
        for record in state.uploads.values() {
            validate_upload_reference(&record.reference)?;
            if record.task_key == task_key
                && record.reference["ownerRuntimeId"] == owner
                && record.session.status == crate::storage::remote::cloud::Status::Uncertain
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn validate_upload_owner(&self, reference: &Value, size: i64) -> Result<()> {
        validate(reference, size)?;
        ensure!(
            reference["ownerRuntimeId"].as_str() == Some(&self.upload_owner()?),
            ResourceUnavailable("Upload session belongs to another Runtime")
        );
        Ok(())
    }
    pub(crate) fn save_upload(
        &self,
        task_key: i64,
        reference: &Value,
        session: &UploadSession,
    ) -> Result<()> {
        self.validate_upload_owner(reference, session.size)?;
        ensure!(
            reference
                .get("confirmedOffset")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                == session.confirmed_offset,
            "Upload progress was not confirmed by the backend"
        );
        ensure!(
            reference["target"]
                .get("path")
                .and_then(Value::as_str)
                .unwrap_or("")
                == session.target.path,
            "Upload target changed"
        );
        let mut state = self.state.lock().unwrap();
        let id = reference["sessionId"].as_str().unwrap();
        if let Some(old) = state.uploads.get(id) {
            require_binding(old, task_key, reference)?;
            ensure!(
                old.session.backend == session.backend && old.session.binding == session.binding,
                ResourceUnavailable("Upload account changed")
            );
            ensure!(
                normalized_path(&old.session.target) == normalized_path(&session.target)
                    && old.session.size == session.size,
                ResourceUnavailable("Upload target changed")
            );
        }
        let mut next = state.clone();
        next.uploads.insert(
            id.into(),
            Record {
                task_key,
                reference: reference.clone(),
                session: session.clone(),
            },
        );
        self.save(&next)?;
        *state = next;
        Ok(())
    }
    pub(crate) fn load_upload(
        &self,
        task_key: i64,
        reference: &Value,
    ) -> Result<Option<UploadSession>> {
        self.validate_upload_owner(reference, i64::MAX)?;
        load_locked(&self.state.lock().unwrap(), task_key, reference)
    }
    pub(crate) fn delete_upload(&self, task_key: i64, reference: &Value) -> Result<()> {
        self.validate_upload_owner(reference, i64::MAX)?;
        let mut state = self.state.lock().unwrap();
        if load_locked(&state, task_key, reference)?.is_none() {
            return Ok(());
        }
        let mut next = state.clone();
        next.uploads
            .remove(reference["sessionId"].as_str().unwrap());
        self.save(&next)?;
        *state = next;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn session() -> UploadSession {
        serde_json::from_value(json!({"backend":"GoogleDrive","target":{"path":"/target","reference":{"id":"F","parentId":"R"}},
            "size":10,"confirmedOffset":3,"status":"UPLOADING","entry":null,
            "secret":"https://www.googleapis.com/upload/drive/v3/files?upload_id=private-session","binding":"account-root"})).unwrap()
    }
    fn reference(store: &Storage) -> Value {
        json!({"sessionId":"12345678-1234-1234-1234-123456789abc","ownerRuntimeId":store.upload_owner().unwrap(),
            "connectionId":"connection","source":{},"target":{"path":"/target"},"sourceVersion":"size-time","confirmedOffset":3})
    }
    #[test]
    fn protected_uploads_bind_tasks_endpoints_versions_and_confirmed_offsets_across_restarts() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::load(root.path()).unwrap();
        let reference = reference(&store);
        let session = session();
        store.save_upload(17, &reference, &session).unwrap();
        let bytes = std::fs::read(&store.path).unwrap();
        assert!(bytes.starts_with(MAGIC));
        assert!(!bytes.windows(7).any(|s| s == b"private"));
        let restored = Storage::load(root.path()).unwrap();
        let loaded = restored.load_upload(17, &reference).unwrap().unwrap();
        assert_eq!(
            serde_json::to_value(loaded).unwrap(),
            serde_json::to_value(&session).unwrap()
        );
        let mut defaults = reference.clone();
        defaults["schemaVersion"] = json!(1);
        defaults["expiresAt"] = json!(100);
        defaults["confirmedOffset"] = json!(1);
        defaults["source"] =
            json!({"protocol":"Local","protocolId":"","path":"","storageReference":null});
        assert!(restored.load_upload(17, &defaults).unwrap().is_some());
        assert!(restored.load_upload(18, &reference).is_err());
        for key in ["ownerRuntimeId", "connectionId", "sourceVersion"] {
            let mut forged = reference.clone();
            forged[key] = json!("other");
            assert!(restored.load_upload(17, &forged).is_err(), "{key}");
        }
        let mut stale = reference.clone();
        stale["confirmedOffset"] = json!(11);
        assert!(restored.load_upload(17, &stale).is_err());
        stale["confirmedOffset"] = json!(2);
        assert!(restored.save_upload(17, &stale, &session).is_err());
        let mut changed = session.clone();
        changed.binding = "other-account".into();
        assert!(restored.save_upload(17, &reference, &changed).is_err());
        let mut changed = session.clone();
        changed.size = 11;
        assert!(restored.save_upload(17, &reference, &changed).is_err());
        assert!(restored.load_upload(17, &reference).unwrap().is_some());
        restored.delete_upload(17, &reference).unwrap();
        assert!(
            Storage::load(root.path())
                .unwrap()
                .load_upload(17, &reference)
                .unwrap()
                .is_none()
        );
    }
    #[test]
    fn protected_upload_persistence_failure_preserves_the_previous_in_memory_record() {
        let root = tempfile::tempdir().unwrap();
        let store = Storage::load(root.path()).unwrap();
        let reference = reference(&store);
        let mut session = session();
        store.save_upload(17, &reference, &session).unwrap();
        std::fs::rename(&store.path, root.path().join("previous")).unwrap();
        std::fs::create_dir(&store.path).unwrap();
        let mut next = reference.clone();
        next["confirmedOffset"] = json!(4);
        session.confirmed_offset = 4;
        assert!(store.save_upload(17, &next, &session).is_err());
        assert_eq!(
            store
                .load_upload(17, &reference)
                .unwrap()
                .unwrap()
                .confirmed_offset,
            3
        );
        assert!(store.delete_upload(17, &reference).is_err());
        assert!(store.load_upload(17, &reference).unwrap().is_some());
    }
}

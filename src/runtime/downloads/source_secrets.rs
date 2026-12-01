use super::{DownloadProgress, DownloadStore, DownloadTask};
use crate::{
    network::download_source::validate_source,
    runtime::config::{private_directory, read_state, write_private},
    storage::accounts::cipher::AccountCipher,
};
use anyhow::{Result, ensure};
use reqwest::{
    Url,
    header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderName, HeaderValue, USER_AGENT},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::ErrorKind};
use zeroize::Zeroizing;

const SECRET_LIMIT: u64 = 64 * 1024;
const KEY_NAME: &str = "source-key.bin";
pub(crate) const DEFAULT_DOWNLOAD_CONNECTIONS: usize = 4;
pub(crate) const MAX_DOWNLOAD_CONNECTIONS: usize = 16;

fn default_connections() -> usize {
    DEFAULT_DOWNLOAD_CONNECTIONS
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DownloadSourceInput {
    pub url: Zeroizing<String>,
    #[serde(default)]
    pub cookie: Zeroizing<String>,
    #[serde(default)]
    pub authorization: Zeroizing<String>,
    #[serde(default)]
    pub user_agent: Zeroizing<String>,
    #[serde(default = "default_connections")]
    pub connections: usize,
    #[serde(default)]
    pub headers: BTreeMap<String, Zeroizing<String>>,
}
impl DownloadSourceInput {
    pub fn request(&self) -> Result<(Url, HeaderMap)> {
        ensure!(self.url.len() <= 16_384, "download source URL is too long");
        let url = Url::parse(&self.url)?;
        validate_source(&url)?;
        ensure!(
            (1..=MAX_DOWNLOAD_CONNECTIONS).contains(&self.connections),
            "invalid download connection count"
        );
        let mut headers = HeaderMap::new();
        for (name, value, limit) in [
            (COOKIE, self.cookie.as_str(), 4_096),
            (AUTHORIZATION, self.authorization.as_str(), 8_192),
            (USER_AGENT, self.user_agent.as_str(), 512),
        ] {
            ensure!(
                value.len() <= limit && !value.chars().any(char::is_control),
                "invalid download header"
            );
            if !value.is_empty() {
                let mut header = HeaderValue::from_str(value)?;
                header.set_sensitive(true);
                headers.insert(name, header);
            }
        }
        ensure!(self.headers.len() <= 16, "too many download headers");
        let mut size = 0;
        for (name, value) in &self.headers {
            ensure!(
                name.len() <= 64 && value.len() <= 4_096,
                "invalid download header length"
            );
            size += name.len() + value.len();
            let name = HeaderName::from_bytes(name.as_bytes())?;
            ensure!(
                !matches!(
                    name.as_str(),
                    "accept-encoding"
                        | "authorization"
                        | "connection"
                        | "content-encoding"
                        | "content-length"
                        | "content-range"
                        | "cookie"
                        | "expect"
                        | "host"
                        | "if-match"
                        | "if-modified-since"
                        | "if-none-match"
                        | "if-range"
                        | "if-unmodified-since"
                        | "keep-alive"
                        | "proxy-authenticate"
                        | "proxy-authorization"
                        | "proxy-connection"
                        | "range"
                        | "te"
                        | "trailer"
                        | "transfer-encoding"
                        | "upgrade"
                ) && !headers.contains_key(&name)
                    && !value.chars().any(char::is_control),
                "invalid download header",
            );
            let mut value = HeaderValue::from_str(value)?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        ensure!(size <= 16_384, "download headers exceed the limit");
        Ok((url, headers))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSource {
    owner: String,
    task: String,
    input: DownloadSourceInput,
}

impl DownloadStore {
    pub fn save_source(&self, owner: &str, id: &str, input: DownloadSourceInput) -> Result<()> {
        input.request()?;
        let state = self.state.lock().expect("download state lock");
        let task = state
            .tasks
            .get(id)
            .filter(|task| task.owner == owner)
            .ok_or_else(|| std::io::Error::from(ErrorKind::NotFound))?;
        ensure!(
            matches!(
                task.progress,
                DownloadProgress::WaitingToStart
                    | DownloadProgress::Queued
                    | DownloadProgress::Paused
                    | DownloadProgress::NeedsSource
                    | DownloadProgress::NeedsRestart
            ),
            "download is not waiting for source credentials"
        );
        self.write_source(task, input, &self.source_cipher(true)?)
    }

    pub(super) fn source_cipher(&self, create: bool) -> Result<AccountCipher> {
        let root = self.path.parent().expect("download state parent");
        let create = create
            && !root.join(KEY_NAME).exists()
            && !std::fs::read_dir(root)?
                .filter_map(Result::ok)
                .any(|entry| entry.path().join("source.bin").exists());
        AccountCipher::load_named(root, KEY_NAME, create)
    }

    pub(super) fn write_source(
        &self,
        task: &DownloadTask,
        input: DownloadSourceInput,
        cipher: &AccountCipher,
    ) -> Result<()> {
        let directory = self
            .path
            .parent()
            .expect("download state parent")
            .join(&task.id);
        private_directory(&directory)?;
        let source = StoredSource {
            owner: task.owner.clone(),
            task: task.id.clone(),
            input,
        };
        let encoded = Zeroizing::new(serde_json::to_vec(&source)?);
        let sealed = cipher.seal(encoded)?;
        ensure!(
            sealed.len() as u64 <= SECRET_LIMIT,
            "download source credentials exceed the limit"
        );
        write_private(&directory.join("source.bin"), &sealed)
    }

    pub fn load_source(&self, owner: &str, id: &str) -> Result<Option<DownloadSourceInput>> {
        let state = self.state.lock().expect("download state lock");
        let task = state
            .tasks
            .get(id)
            .filter(|task| task.owner == owner)
            .ok_or_else(|| std::io::Error::from(ErrorKind::NotFound))?;
        if !matches!(
            task.progress,
            DownloadProgress::Queued | DownloadProgress::Downloading
        ) {
            return Ok(None);
        }
        let root = self.path.parent().expect("download state parent");
        let Some(sealed) = read_state(&root.join(id).join("source.bin"), SECRET_LIMIT)? else {
            return Ok(None);
        };
        let cipher = self.source_cipher(false)?;
        let clear = cipher.open(&sealed)?;
        let source: StoredSource = serde_json::from_slice(&clear)?;
        ensure!(
            source.owner == owner && source.task == id,
            "download credential identity mismatch"
        );
        Ok(Some(source.input))
    }

    pub(super) fn delete_source(&self, id: &str) -> Result<()> {
        let root = self.path.parent().expect("download state parent");
        match std::fs::remove_file(root.join(id).join("source.bin")) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::{DownloadEndpoint, DownloadTarget};

    #[test]
    fn source_credentials_are_encrypted_and_bound_to_the_task_after_reopen() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = DownloadStore::load(root.path())?;
        let destination = DownloadTarget {
            endpoint: DownloadEndpoint::Local,
            directory: root.path().to_string_lossy().into_owned(),
            file_name: "fixture.bin".into(),
        };
        let task = store.admit("owner", "id", [0; 32], destination.clone(), true)?;
        let other = store.admit("owner", "other", [1; 32], destination, true)?;
        let input = DownloadSourceInput {
            url: Zeroizing::new("https://example.org/test?token=secret-link".into()),
            cookie: Zeroizing::new("cookie=secret-cookie".into()),
            authorization: Zeroizing::new("Bearer secret-auth".into()),
            user_agent: Zeroizing::new(String::new()),
            connections: 16,
            headers: BTreeMap::from([(
                "X-Source-Token".into(),
                Zeroizing::new("secret-header".into()),
            )]),
        };
        store.save_source("owner", &task.id, input)?;
        drop(store);
        let store = DownloadStore::load(root.path())?;
        let source = store.load_source("owner", &task.id)?.expect("saved source");
        assert_eq!(source.request()?.1[AUTHORIZATION], "Bearer secret-auth");
        assert_eq!(source.request()?.1["x-source-token"], "secret-header");
        assert_eq!(source.connections, 16);
        assert!(store.load_source("another-owner", &task.id).is_err());
        let download_root = root.path().join("downloads");
        let state = std::fs::read_to_string(download_root.join("tasks.json"))?;
        assert!(!state.contains("secret-"));
        let stored = std::fs::read(download_root.join(&task.id).join("source.bin"))?;
        assert!(
            !stored
                .windows(b"secret-".len())
                .any(|bytes| bytes == b"secret-")
        );
        private_directory(&download_root.join(&other.id))?;
        std::fs::write(download_root.join(&other.id).join("source.bin"), stored)?;
        assert!(store.load_source("owner", &other.id).is_err());
        store.begin_download("owner", &task.id)?;
        store.finish_source(
            "owner",
            &task.id,
            DownloadProgress::ReadyToDeliver {
                size: 10,
                sha256: [7; 32],
            },
        )?;
        assert!(!download_root.join(&task.id).join("source.bin").exists());
        assert!(store.load_source("owner", &task.id)?.is_none());
        Ok(())
    }
}

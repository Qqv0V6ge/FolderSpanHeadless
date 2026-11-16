use crate::{
    networks::safe_segment,
    reply::{PlatformFailure, ResourceUnavailable},
};
use anyhow::{Result, ensure};
use futures_util::StreamExt;
use reqwest::Response;

#[derive(Debug)]
pub(crate) struct HttpStatus(pub u16);
impl std::fmt::Display for HttpStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "storage HTTP status {}", self.0)
    }
}
impl std::error::Error for HttpStatus {}
pub(crate) fn success(response: Response) -> Result<Response> {
    if !response.status().is_success() {
        return Err(
            anyhow::Error::new(HttpStatus(response.status().as_u16())).context(PlatformFailure)
        );
    }
    Ok(response)
}
pub(crate) fn checked_path(path: &str) -> Result<()> {
    ensure!(
        path.starts_with('/')
            && path.encode_utf16().count() <= 16 * 1024
            && !path.chars().any(char::is_control),
        "invalid cloud path"
    );
    let normalized = path.replace('\\', "/");
    ensure!(
        normalized.trim_matches('/').is_empty()
            || normalized.trim_matches('/').split('/').all(safe_segment),
        "invalid cloud path"
    );
    Ok(())
}
pub(crate) async fn text(response: Response) -> Result<String> {
    let mut stream = response.bytes_stream();
    let mut bytes = Vec::new();
    while let Some(part) = stream.next().await {
        let part = part.map_err(|_| PlatformFailure)?;
        ensure!(
            part.len() <= 8 * 1024 * 1024 - bytes.len(),
            ResourceUnavailable("storage response exceeds limit")
        );
        bytes.extend_from_slice(&part);
    }
    String::from_utf8(bytes).map_err(|_| ResourceUnavailable("invalid storage response").into())
}

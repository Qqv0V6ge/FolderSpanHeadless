mod transfer;

use crate::network::outbound_http::isolated_client;
use anyhow::{Result, ensure};
use reqwest::{
    Client, Response, Url,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{ACCEPT_ENCODING, HeaderMap, HeaderValue, IF_RANGE, LOCATION, RANGE},
};
use sha2::{Digest, Sha256};
use std::{net::IpAddr, ops::RangeInclusive, sync::Arc};
use tokio::io::{AsyncWrite, AsyncWriteExt};

const MAX_REDIRECTS: usize = 5;

pub struct DownloadSourceClient(Client, tokio::sync::Semaphore);

pub struct DownloadRepresentation {
    resource: Url,
    validator: HeaderValue,
    pub length: u64,
}

pub enum RangeSupport {
    Supported(DownloadRepresentation),
    SingleStream,
}

#[derive(Debug)]
pub struct RepresentationChanged;
impl std::fmt::Display for RepresentationChanged {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("download representation changed")
    }
}
impl std::error::Error for RepresentationChanged {}

impl DownloadSourceClient {
    pub fn new() -> Result<Self> {
        Ok(Self(
            isolated_client()
                .dns_resolver(Arc::new(SourceResolver))
                .build()?,
            tokio::sync::Semaphore::new(24),
        ))
    }

    pub async fn probe(&self, url: Url, headers: &HeaderMap) -> Result<RangeSupport> {
        let response = self.get(url, headers, Some(0..=0), None).await?;
        if matches!(response.status().as_u16(), 200 | 416) {
            return Ok(RangeSupport::SingleStream);
        }
        let mut response = response
            .error_for_status()
            .map_err(reqwest::Error::without_url)?;
        let Some((0, 0, length)) = response_range(&response) else {
            return Ok(RangeSupport::SingleStream);
        };
        let Some(validator) = strong_etag(&response).cloned() else {
            return Ok(RangeSupport::SingleStream);
        };
        let resource = resource_url(response.url());
        let mut count = 0;
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)?
        {
            count += chunk.len();
            if count > 1 {
                return Ok(RangeSupport::SingleStream);
            }
        }
        if count != 1 {
            return Ok(RangeSupport::SingleStream);
        }
        Ok(RangeSupport::Supported(DownloadRepresentation {
            resource,
            validator,
            length,
        }))
    }

    pub async fn write_range<W: AsyncWrite + Unpin>(
        &self,
        url: Url,
        headers: &HeaderMap,
        representation: &DownloadRepresentation,
        range: RangeInclusive<u64>,
        output: &mut W,
    ) -> Result<[u8; 32]> {
        ensure!(
            !range.is_empty() && *range.end() < representation.length,
            "invalid download range"
        );
        let mut response = self
            .get(
                url,
                headers,
                Some(range.clone()),
                Some(&representation.validator),
            )
            .await?;
        if matches!(response.status().as_u16(), 200 | 416) {
            return Err(RepresentationChanged.into());
        }
        response = response
            .error_for_status()
            .map_err(reqwest::Error::without_url)?;
        ensure!(
            response_range(&response)
                == Some((*range.start(), *range.end(), representation.length))
                && strong_etag(&response) == Some(&representation.validator)
                && resource_url(response.url()) == representation.resource,
            RepresentationChanged,
        );
        let expected = range.end() - range.start() + 1;
        let mut received = 0;
        let mut hash = Sha256::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)?
        {
            ensure!(
                chunk.len() as u64 <= expected - received,
                RepresentationChanged
            );
            output.write_all(&chunk).await?;
            hash.update(&chunk);
            received += chunk.len() as u64;
        }
        ensure!(received == expected, "download range ended early");
        output.flush().await?;
        Ok(hash.finalize().into())
    }

    pub async fn get(
        &self,
        mut url: Url,
        request_headers: &HeaderMap,
        range: Option<RangeInclusive<u64>>,
        validator: Option<&HeaderValue>,
    ) -> Result<Response> {
        validate_source(&url)?;
        let origin = url.origin();
        for hop in 0..=MAX_REDIRECTS {
            let mut request = self.0.get(url.clone()).header(ACCEPT_ENCODING, "identity");
            if url.origin() == origin {
                request = request.headers(request_headers.clone());
            }
            if let Some(range) = &range {
                ensure!(!range.is_empty(), "invalid download range");
                request = request.header(RANGE, format!("bytes={}-{}", range.start(), range.end()));
                if let Some(validator) = validator {
                    request = request.header(IF_RANGE, validator);
                }
            }
            let response = request.send().await.map_err(reqwest::Error::without_url)?;
            if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                return Ok(response);
            }
            ensure!(hop < MAX_REDIRECTS, "download redirect limit exceeded");
            let location = response
                .headers()
                .get(LOCATION)
                .ok_or_else(|| anyhow::anyhow!("download redirect has no location"))?;
            let next = url.join(location.to_str()?)?;
            validate_source(&next)?;
            ensure!(
                url.scheme() != "https" || next.scheme() == "https",
                "download redirect downgraded TLS"
            );
            url = next;
        }
        unreachable!("bounded redirect loop returns")
    }
}

fn resource_url(url: &Url) -> Url {
    let mut resource = url.clone();
    resource.set_fragment(None);
    resource
}

fn strong_etag(response: &Response) -> Option<&HeaderValue> {
    let tag = response.headers().get(reqwest::header::ETAG)?;
    let bytes = tag.as_bytes();
    (bytes.len() >= 2
        && bytes[0] == b'"'
        && bytes[bytes.len() - 1] == b'"'
        && bytes[1..bytes.len() - 1]
            .iter()
            .all(|b| *b >= 0x21 && *b != b'"' && *b != 0x7f))
    .then_some(tag)
}

pub(crate) fn response_range(response: &Response) -> Option<(u64, u64, u64)> {
    if response.status().as_u16() != 206
        || response
            .headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .is_some_and(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return None;
    }
    let range = response
        .headers()
        .get(reqwest::header::CONTENT_RANGE)?
        .to_str()
        .ok()?;
    parse_range(range)
}

fn parse_range(value: &str) -> Option<(u64, u64, u64)> {
    let (unit, range) = value.split_once(' ')?;
    if !unit.eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (bounds, length) = range.split_once('/')?;
    let (first, last) = bounds.split_once('-')?;
    let first: u64 = first.parse().ok()?;
    let last: u64 = last.parse().ok()?;
    let length: u64 = length.parse().ok()?;
    (first <= last && last < length).then_some((first, last, length))
}

struct SourceResolver;

impl Resolve for SourceResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let addresses = tokio::net::lookup_host((name.as_str(), 0))
                .await?
                .collect::<Vec<_>>();
            if addresses.is_empty()
                || addresses
                    .iter()
                    .any(|address| !allowed_address(address.ip()))
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "download source address is restricted",
                )
                .into());
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

pub(crate) fn validate_source(url: &Url) -> Result<()> {
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none(),
        "invalid download source URL",
    );
    let host = url
        .host()
        .ok_or_else(|| anyhow::anyhow!("download source requires a host"))?;
    let allowed = match host {
        url::Host::Ipv4(ip) => allowed_address(ip.into()),
        url::Host::Ipv6(ip) => allowed_address(ip.into()),
        url::Host::Domain(name) => {
            let base = name.trim_end_matches('.');
            base.contains('.') && !base.ends_with(".local") && !base.ends_with(".localhost")
        }
    };
    ensure!(allowed, "download source address is restricted");
    Ok(())
}

fn allowed_address(address: IpAddr) -> bool {
    let global = match address {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            !(a == 0
                || a >= 224
                || ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_documentation()
                || matches!((a, b, c), (192, 0, 0) | (192, 88, 99))
                || a == 100 && (64..128).contains(&b)
                || a == 198 && (18..20).contains(&b))
        }
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            a & 0xe000 == 0x2000
                && !(a == 0x2001 && (b < 0x200 || b == 0x0db8))
                && a != 0x2002
                && a != 0x3fff
        }
    };
    global
        && if_addrs::get_if_addrs()
            .is_ok_and(|interfaces| interfaces.iter().all(|interface| interface.ip() != address))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn custom_headers_cookie_and_token_stop_at_an_origin_change() -> Result<()> {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move {
            for expect_credentials in [true, false] {
                let (mut socket, _) = listener.accept().await?;
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await?);
                    ensure!(request.len() <= 8_192, "oversized test request");
                }
                let text = String::from_utf8(request)?.to_ascii_lowercase();
                for header in [
                    "x-test-token: fixture",
                    "authorization: bearer fixture",
                    "cookie: session=fixture",
                ] {
                    assert_eq!(text.contains(header), expect_credentials);
                }
                if expect_credentials {
                    socket.write_all(format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://other.test:{}/fixture\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        address.port()
                    ).as_bytes()).await?;
                } else {
                    socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                        )
                        .await?;
                }
            }
            Ok::<_, anyhow::Error>(())
        });
        let client = DownloadSourceClient(
            isolated_client()
                .resolve("source.test", address)
                .resolve("other.test", address)
                .build()?,
            tokio::sync::Semaphore::new(12),
        );
        let source =
            serde_json::from_value::<crate::downloads::DownloadSourceInput>(serde_json::json!({
                "url": format!("http://source.test:{}/fixture", address.port()),
                "headers": {"X-Test-Token": "fixture"}, "connections": 6,
                "cookie": "session=fixture", "authorization": "Bearer fixture"
            }))?;
        let (url, headers) = source.request()?;
        assert_eq!(
            client.get(url, &headers, None, None).await?.text().await?,
            "ok"
        );
        server.await??;
        Ok(())
    }

    #[tokio::test]
    async fn range_body_is_streamed_only_with_the_probed_validator_and_exact_bounds() -> Result<()>
    {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let server = tokio::spawn(async move {
            for (range, content_range, body) in [
                ("0-0", "0-0/4", "A"),
                ("1-3", "1-3/4", "BCD"),
                ("1-3", "0-2/4", "ABC"),
            ] {
                let (mut stream, _) = listener.accept().await?;
                let mut bytes = Vec::new();
                while !bytes.ends_with(b"\r\n\r\n") {
                    bytes.push(stream.read_u8().await?);
                    ensure!(bytes.len() <= 8192, "oversized request");
                }
                let request = String::from_utf8(bytes)?.to_ascii_lowercase();
                ensure!(request.contains(&format!("\r\nrange: bytes={range}\r\n")));
                if range != "0-0" {
                    ensure!(request.contains("\r\nif-range: \"v1\"\r\n"));
                }
                let message = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {content_range}\r\nETag: \"v1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(message.as_bytes()).await?;
            }
            Ok::<_, anyhow::Error>(())
        });

        let client = DownloadSourceClient(
            isolated_client().resolve("fixture.test", address).build()?,
            tokio::sync::Semaphore::new(12),
        );
        let url = Url::parse(&format!("http://fixture.test:{}/file", address.port()))?;
        let headers = HeaderMap::new();
        let RangeSupport::Supported(representation) = client.probe(url.clone(), &headers).await?
        else {
            anyhow::bail!("fixture did not advertise ranges");
        };
        let mut output = Vec::new();
        let hash = client
            .write_range(url.clone(), &headers, &representation, 1..=3, &mut output)
            .await?;
        assert_eq!(output, b"BCD");
        assert_eq!(hash, <[u8; 32]>::from(Sha256::digest(b"BCD")));
        output.clear();
        let bad = client
            .write_range(url, &headers, &representation, 1..=3, &mut output)
            .await
            .unwrap_err();
        assert!(bad.is::<RepresentationChanged>());
        assert!(output.is_empty());
        server.await??;
        Ok(())
    }

    #[test]
    fn content_range_requires_explicit_matching_representation_length() {
        assert_eq!(parse_range("bytes 5-9/10"), Some((5, 9, 10)));
        for malformed in [
            "bytes 5-9/*",
            "bytes 5-10/10",
            "bytes 9-5/10",
            "items 5-9/10",
        ] {
            assert_eq!(parse_range(malformed), None);
        }
    }

    #[test]
    fn initial_and_redirect_urls_share_the_source_boundary() -> Result<()> {
        let public = Url::parse("https://downloads.example.org/file.zip")?;
        assert!(validate_source(&public).is_ok());
        for location in [
            "file:///etc/hosts",
            "https://user:password@downloads.example.org/file.zip",
            "https://localhost./file.zip",
            "http://127.1/file.zip",
            "http://192.168.0.1/file.zip",
            "http://169.254.169.254/file.zip",
            "http://100.96.1.5/file.zip",
            "http://[::ffff:127.0.0.1]/file.zip",
            "http://[fe80::1]/file.zip",
        ] {
            assert!(validate_source(&public.join(location)?).is_err());
        }
        Ok(())
    }
}

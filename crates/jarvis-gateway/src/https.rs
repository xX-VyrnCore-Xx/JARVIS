//! The one real network transport (ADR-019). It is never the default: production keeps
//! `DisabledTransport` until the owner supplies a key and a later change wires this in. It only
//! talks to an explicit allowlist of hosts over https, follows no redirect, uses no proxy (not even
//! one named in the environment), caps the response size and never logs headers or bodies.

use crate::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use std::time::Duration;

pub const MAX_RESPONSE: u64 = 1 << 20;

pub struct HttpsTransport {
    /// Exact authorities (`host` or `host:port`, lowercase) that may be contacted.
    allowed: Vec<String>,
}

impl HttpsTransport {
    pub fn new(allowed: &[&str]) -> Self {
        Self {
            allowed: allowed.iter().map(|a| a.to_ascii_lowercase()).collect(),
        }
    }

    /// `true` only for `https://<allowed authority>/...` with nothing odd in the URL.
    fn url_ok(&self, url: &str) -> bool {
        let Some(rest) = url.strip_prefix("https://") else {
            return false;
        };
        if url.bytes().any(|b| b <= b' ' || b == 0x7f || b == b'\\') {
            return false;
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let authority = rest[..end].to_ascii_lowercase();
        !authority.contains('@') && self.allowed.contains(&authority)
    }
}

impl Transport for HttpsTransport {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if !self.url_ok(&req.url) || !matches!(req.method, "GET" | "POST") {
            return Err(TransportError::Connect);
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .proxy(None)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_millis(req.timeout_ms.max(1))))
            .build()
            .into();
        let result = if req.method == "POST" {
            let mut b = agent.post(&req.url);
            for (k, v) in &req.headers {
                b = b.header(k.as_str(), v.as_str());
            }
            b.send(req.body.as_str())
        } else {
            let mut b = agent.get(&req.url);
            for (k, v) in &req.headers {
                b = b.header(k.as_str(), v.as_str());
            }
            b.call()
        };
        let mut resp = result.map_err(|e| match e {
            ureq::Error::Timeout(_) => TransportError::Timeout,
            _ => TransportError::Connect,
        })?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE)
            .read_to_string()
            .map_err(|e| match e {
                ureq::Error::Timeout(_) => TransportError::Timeout,
                _ => TransportError::Connect,
            })?;
        Ok(HttpResponse { status, body })
    }
}

/// Why a download stopped. Plain words, never a URL with a signature in it.
#[derive(Debug, PartialEq, Eq)]
pub enum DownloadError {
    /// The address (or a redirect) is not https on an allowed host.
    Refused,
    Connect,
    Status(u16),
    TooLarge,
    Write,
}

/// Download one file for the voice models (ADR-028). The first address and every redirect must be https
/// on a host `allow` accepts (at most four hops, each checked); no proxy, no cookies, no credentials.
/// The body is written to `dest` and stops at `max` bytes. The caller verifies what arrived (a pinned
/// SHA-256): this function does not decide whether the file is the right one.
pub fn download(
    url: &str,
    dest: &std::path::Path,
    max: u64,
    allow: &dyn Fn(&str) -> bool,
    progress: &dyn Fn(u64),
) -> Result<u64, DownloadError> {
    use std::io::{Read, Write};
    let host_of = |u: &str| -> Option<String> {
        let rest = u.strip_prefix("https://")?;
        if u.bytes().any(|b| b <= b' ' || b == 0x7f || b == b'\\') {
            return None;
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let a = rest[..end].to_ascii_lowercase();
        (!a.contains('@') && !a.contains(':') && !a.is_empty()).then_some(a)
    };
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(3600)))
        .build()
        .into();
    let mut current = url.to_string();
    for _ in 0..5 {
        if !host_of(&current).is_some_and(|h| allow(&h)) {
            return Err(DownloadError::Refused);
        }
        let mut resp = agent
            .get(&current)
            .call()
            .map_err(|_| DownloadError::Connect)?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            current = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
                .ok_or(DownloadError::Refused)?;
            continue;
        }
        if status != 200 {
            return Err(DownloadError::Status(status));
        }
        let mut reader = resp.body_mut().with_config().limit(max + 1).reader();
        let mut out = std::fs::File::create(dest).map_err(|_| DownloadError::Write)?;
        let (mut total, mut buf) = (0u64, vec![0u8; 64 * 1024]);
        loop {
            let n = reader.read(&mut buf).map_err(|_| DownloadError::Connect)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > max {
                return Err(DownloadError::TooLarge);
            }
            out.write_all(&buf[..n]).map_err(|_| DownloadError::Write)?;
            progress(total);
        }
        out.flush().map_err(|_| DownloadError::Write)?;
        return Ok(total);
    }
    Err(DownloadError::Refused)
}

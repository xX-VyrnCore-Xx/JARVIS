//! The one real network transport (ADR-019). It is never the default: production keeps
//! `DisabledTransport` until the owner supplies a key and a later change wires this in. It only
//! talks to an explicit allowlist of hosts over https, follows no redirect, uses no proxy (not even
//! one named in the environment), caps the response size and never logs headers or bodies.

use crate::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use std::time::Duration;

pub const MAX_RESPONSE: u64 = 1 << 20;

/// What every outgoing connection of the core has in common (ADR-019, ADR-047): https only, no redirect
/// followed, no proxy, the system's fixed set of public roots (never "accept anything"), a small cap on the
/// headers a server may send, and a time limit on every phase, so a server that stalls is dropped after
/// seconds instead of holding a thread for as long as the overall limit.
pub fn harden(
    b: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>,
) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    use ureq::tls::{RootCerts, TlsConfig};
    b.https_only(true)
        .max_redirects(0)
        .proxy(None)
        .http_status_as_error(false)
        .max_response_header_size(16 * 1024)
        .timeout_resolve(Some(Duration::from_secs(10)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .tls_config(TlsConfig::builder().root_certs(RootCerts::WebPki).build())
}

/// The agent for one request. A model that thinks sends nothing until it has an answer, so the first-byte and
/// read limits follow the request's own time limit instead of the short defaults of `harden` (which would cut a
/// slow cloud model off after 30 seconds even when the caller allowed a minute).
pub(crate) fn request_agent(timeout_ms: u64) -> ureq::Agent {
    let t = Duration::from_millis(timeout_ms.max(1));
    harden(ureq::Agent::config_builder())
        .timeout_global(Some(t))
        .timeout_recv_response(Some(t))
        .timeout_per_read(Some(t))
        .build()
        .into()
}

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
        let agent = request_agent(req.timeout_ms);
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
    let agent: ureq::Agent = harden(ureq::Agent::config_builder())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_on_an_exact_allowed_authority_passes_the_url_check() {
        let t = HttpsTransport::new(&["api.example.com", "Other.Example.com:8443"]);
        for ok in [
            "https://api.example.com/v1/x",
            "https://API.example.com/",
            "https://other.example.com:8443/a?b=c#d",
        ] {
            assert!(t.url_ok(ok), "{ok}");
        }
        for bad in [
            "http://api.example.com/",
            "https://api.example.com.evil.test/",
            "https://evil.test/api.example.com",
            "https://api.example.com@evil.test/",
            "https://evil.test@api.example.com/",
            "https://api.example.com:444/",
            "https://api.example.com./",
            "https://api.example.com\\evil.test/",
            "https://api.example.com/\n",
            "https://api.example.com /x",
            "ftp://api.example.com/",
            "//api.example.com/",
            "",
        ] {
            assert!(!t.url_ok(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_download_is_refused_before_any_connection_unless_https_on_an_allowed_host() {
        let dest = std::env::temp_dir().join("jarvis-https-refused.bin");
        let allow = |h: &str| h == "files.example.com";
        for url in [
            "http://files.example.com/a",
            "https://evil.test/a",
            "https://files.example.com@evil.test/a",
            "https://files.example.com:8443/a",
            "files.example.com/a",
        ] {
            assert_eq!(
                download(url, &dest, 10, &allow, &|_| {}),
                Err(DownloadError::Refused),
                "{url}"
            );
        }
        assert!(!dest.exists());
    }

    #[test]
    fn a_slow_model_is_not_cut_off_by_the_short_defaults() {
        let cfg = request_agent(55_000);
        let t = cfg.config().timeouts();
        assert_eq!(t.recv_response, Some(Duration::from_millis(55_000)));
        assert!(cfg.config().timeout_per_read().is_some());
        assert_eq!(t.global, Some(Duration::from_millis(55_000)));
        assert!(
            t.connect.is_some(),
            "connecting still has its own short limit"
        );
    }

    #[test]
    fn the_hardened_agent_keeps_every_limit() {
        let cfg = harden(ureq::Agent::config_builder()).build();
        assert!(cfg.https_only());
        assert_eq!(cfg.max_redirects(), 0);
        assert!(cfg.proxy().is_none());
        assert!(cfg.timeout_per_read().is_some() && cfg.timeouts().connect.is_some());
        assert_eq!(cfg.max_response_header_size(), 16 * 1024);
    }
}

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

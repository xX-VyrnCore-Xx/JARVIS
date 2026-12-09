//! The real network for reading web pages (ADR-038). The page rules are in `jarvis-tools::web`; this
//! only makes the two calls it asks for. The name is resolved by the system (with a time limit), the
//! core checks every address, and the connection is then made to exactly the address it checked, with the
//! host name used only for the certificate and the Host line. No redirect is followed here (the core
//! does it, checking each hop), no proxy is used (not even one named in the environment), no cookies,
//! no `Referer`, GET only, and at most `max_body + 1` bytes are read.

use jarvis_tools::web::{Resolver, Response, Transport, Url};
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::mpsc;
use std::time::Duration;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver as UreqResolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

const TIMEOUT: Duration = Duration::from_secs(15);
const DNS_TIMEOUT: Duration = Duration::from_secs(8);

/// Name lookup through the operating system, abandoned after a few seconds.
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        let (tx, rx) = mpsc::channel();
        let host = host.to_string();
        std::thread::spawn(move || {
            let r = (host.as_str(), 443u16)
                .to_socket_addrs()
                .map(|i| i.map(|a| a.ip()).collect::<Vec<_>>());
            let _ = tx.send(r);
        });
        match rx.recv_timeout(DNS_TIMEOUT) {
            Ok(Ok(v)) if !v.is_empty() => Ok(v),
            _ => Err("lookup failed".into()),
        }
    }
}

/// Always answers with the one address the core already checked.
#[derive(Debug)]
struct Pinned(IpAddr);

impl UreqResolver for Pinned {
    fn resolve(
        &self,
        _uri: &Uri,
        _config: &Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut v = self.empty();
        v.push(SocketAddr::new(self.0, 443));
        Ok(v)
    }
}

pub struct HttpsGet;

impl Transport for HttpsGet {
    fn get(&self, url: &Url, ip: IpAddr, max_body: usize) -> Result<Response, String> {
        let config = Config::builder()
            .https_only(true)
            .max_redirects(0)
            .proxy(None)
            .http_status_as_error(false)
            .timeout_global(Some(TIMEOUT))
            .user_agent(format!("JARVIS/{}", env!("CARGO_PKG_VERSION")))
            .build();
        let agent = ureq::Agent::with_parts(config, DefaultConnector::default(), Pinned(ip));
        let mut resp = agent
            .get(&url.as_string())
            .header(
                "Accept",
                "text/html, text/plain, text/markdown, application/json, application/xml, text/xml",
            )
            .call()
            .map_err(|e| e.to_string())?;
        let header = |name: &str| {
            resp.headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let (location, content_type) = (header("location"), header("content-type"));
        let status = resp.status().as_u16();
        // A redirect or an error page has nothing the core wants to read: do not download it.
        let mut body = Vec::new();
        if status == 200 {
            resp.body_mut()
                .as_reader()
                .take(max_body as u64 + 1)
                .read_to_end(&mut body)
                .map_err(|e| e.to_string())?;
        }
        Ok(Response {
            status,
            location,
            content_type,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_resolver_gives_addresses_and_a_closed_port_is_a_plain_error() {
        // `localhost` resolves (to loopback, which the core's policy then refuses).
        let ips = SystemResolver.resolve("localhost").expect("localhost");
        assert!(ips.iter().all(IpAddr::is_loopback));
        let u = jarvis_tools::web::parse_url("https://example.com/").unwrap();
        // Nothing listens on loopback 443 in the test environment: a connection error, quickly, with no proxy.
        let t0 = std::time::Instant::now();
        assert!(HttpsGet
            .get(&u, "127.0.0.1".parse().unwrap(), 1024)
            .is_err());
        assert!(t0.elapsed() < Duration::from_secs(20));
    }
}

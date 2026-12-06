//! The HTTPS transport (ADR-019): what it refuses before any connection, and that an allowed
//! attempt really goes out directly (no proxy). Loopback only: no host on the internet is contacted.

use jarvis_gateway::https::HttpsTransport;
use jarvis_gateway::transport::{HttpRequest, Transport, TransportError};
use std::io::ErrorKind;
use std::net::TcpListener;
use std::time::{Duration, Instant};

fn req(method: &'static str, url: &str) -> HttpRequest {
    HttpRequest {
        method,
        url: url.into(),
        headers: vec![("authorization".into(), "Bearer test-token".into())],
        body: "{}".into(),
        timeout_ms: 2_000,
    }
}

/// Connections the listener has received so far.
fn accepted(l: &TcpListener) -> usize {
    let mut n = 0;
    loop {
        match l.accept() {
            Ok(_) => n += 1,
            Err(e) if e.kind() == ErrorKind::WouldBlock => return n,
            Err(_) => return n,
        }
    }
}

#[test]
fn the_https_transport_refuses_what_is_not_allowed_and_goes_out_directly_when_allowed() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.set_nonblocking(true).unwrap();
    let port = l.local_addr().unwrap().port();
    let me = format!("127.0.0.1:{port}");
    let t = HttpsTransport::new(&[&me, "integrate.api.nvidia.com"]);

    // Refused before any connection is made.
    let refused = [
        format!("http://{me}/v1"),                                // not https
        format!("https://127.0.0.1:{}/v1", port.wrapping_add(1)), // another port
        format!("https://{me}@evil.example/v1"),                  // user information
        format!("https://evil.example@{me}/v1"),
        format!("https://{me}.evil.example/v1"), // look-alike host
        format!("https://evil.example/?h={me}"), // host only in the query
        format!("https://{me}\\@evil.example/"), // backslash tricks
        format!("https://{me}/a b"),             // whitespace
        "https://integrate.api.nvidia.com.evil.example/v1".to_string(),
        "ftp://integrate.api.nvidia.com/v1".to_string(),
        String::new(),
    ];
    for url in &refused {
        assert_eq!(
            t.send(&req("POST", url)).unwrap_err(),
            TransportError::Connect,
            "{url}"
        );
    }
    assert_eq!(
        t.send(&req("DELETE", &format!("https://{me}/v1")))
            .unwrap_err(),
        TransportError::Connect
    );
    assert_eq!(
        accepted(&l),
        0,
        "nothing was contacted for a refused request"
    );

    // An environment proxy must not capture the request: it still reaches the allowed address.
    std::env::set_var("HTTPS_PROXY", "http://127.0.0.1:1");
    std::env::set_var("ALL_PROXY", "http://127.0.0.1:1");
    let start = Instant::now();
    // The listener is not a TLS server, so the handshake cannot finish: an error, never a response.
    let e = t
        .send(&req("POST", &format!("https://{me}/v1/chat/completions")))
        .unwrap_err();
    assert!(matches!(
        e,
        TransportError::Connect | TransportError::Timeout
    ));
    assert!(start.elapsed() < Duration::from_secs(5));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        accepted(&l),
        1,
        "one direct connection, not through the proxy"
    );
}

#[test]
fn a_download_refuses_anything_but_https_on_an_allowed_host_before_any_request() {
    use jarvis_gateway::https::{download, DownloadError};
    let dest = std::env::temp_dir().join(format!("dl-{}", std::process::id()));
    let allow = |h: &str| h == "huggingface.co";
    for url in [
        "http://huggingface.co/a",
        "https://evil.example/a",
        "https://huggingface.co@evil.example/a",
        "https://huggingface.co:444/a",
        "https://huggingface.co/a b",
        "file:///etc/passwd",
    ] {
        assert_eq!(
            download(url, &dest, 10, &allow, &|_| {}),
            Err(DownloadError::Refused),
            "{url}"
        );
    }
    assert!(!dest.exists());
}

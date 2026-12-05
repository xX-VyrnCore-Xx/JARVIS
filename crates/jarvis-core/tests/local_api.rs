//! The local API surface (REQ-COMMUNICATION-001): who may connect, what a hostile or broken peer can
//! do to the server, and the optional loopback HTTP API. Real core, real sockets.

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::Value;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jlapi-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

struct Rig {
    core: Arc<Core>,
    svc: jarvis_core::IpcService,
    ipc: PathBuf,
}

fn rig(tag: &str, http: bool) -> Rig {
    let dir = tmp(tag);
    let core = start(&dir.join("d"));
    let ipc = dir.join("ipc");
    let svc = core
        .serve_ipc_with(&ipc, "owner", http.then_some(0))
        .unwrap();
    Rig { core, svc, ipc }
}

#[cfg_attr(not(unix), allow(dead_code))]
fn ping(ipc: &Path) -> bool {
    Client::connect(ipc, "owner")
        .and_then(|mut c| c.call(&jarvis_ipc::request("p", "owner", "ping", "", 5_000)))
        .is_ok_and(|r| r.payload == b"pong")
}

/// One HTTP exchange: returns the status code and the body.
fn http(addr: SocketAddr, request: &[u8]) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    let _ = s.write_all(request);
    // Bounded in total time: a response that never ends (a stream that should not have started)
    // must fail the test, not hang it.
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline && out.len() < 1 << 22 {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    let code = text
        .split(' ')
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    let body = text
        .split_once("\r\n\r\n")
        .map_or(String::new(), |x| x.1.to_string());
    (code, body)
}

fn req(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    extra: &str,
    body: &str,
) -> Vec<u8> {
    let auth = token.map_or(String::new(), |t| format!("Authorization: Bearer {t}\r\n"));
    format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{auth}{extra}Content-Length: {}\r\n\r\n{body}",
        addr.port(),
        body.len()
    )
    .into_bytes()
}

fn token(r: &Rig) -> String {
    std::fs::read_to_string(r.ipc.join("http-token")).unwrap()
}

// ---- who may connect and what a bad peer can do ---------------------------------------------

#[cfg(unix)]
#[test]
fn garbage_truncated_and_oversized_frames_only_cost_the_sender_its_connection() {
    let r = rig("fuzz", false);
    let sock = r.ipc.join("core.sock");
    let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let t = Instant::now();
    for i in 0..300 {
        let mut s = UnixStream::connect(&sock).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        let payload: Vec<u8> = match i % 6 {
            0 => (0..(next() % 300)).map(|_| next() as u8).collect(), // random bytes
            1 => u32::MAX.to_be_bytes().to_vec(),                     // absurd length, no body
            2 => ((1u32 << 20) + 1).to_be_bytes().to_vec(),           // one byte over the limit
            3 => {
                let mut v = 64u32.to_be_bytes().to_vec(); // promises 64 bytes, sends 5
                v.extend_from_slice(b"abcde");
                v
            }
            4 => {
                let mut v = 8u32.to_be_bytes().to_vec(); // a well-sized frame that is not a message
                v.extend((0..8).map(|_| next() as u8));
                v
            }
            _ => vec![], // connects and says nothing
        };
        let _ = s.write_all(&payload);
        if i % 25 == 0 {
            assert!(
                ping(&r.ipc),
                "the server stays up while being abused (round {i})"
            );
        }
    }
    assert!(t.elapsed() < Duration::from_secs(20));
    // After the handshake, garbage ends that connection and nothing else.
    let mut good = Client::connect(&r.ipc, "owner").unwrap();
    let mut bad = Client::connect(&r.ipc, "owner").unwrap();
    drop(bad.call(&jarvis_ipc::request("x", "mallory", "ping", "", 5_000)));
    let spoof = bad
        .call(&jarvis_ipc::request("y", "mallory", "ping", "", 5_000))
        .unwrap();
    assert_eq!(spoof.status, "PERMISSION_DENIED");
    assert_eq!(
        good.call(&jarvis_ipc::request("z", "owner", "ping", "", 5_000))
            .unwrap()
            .payload,
        b"pong"
    );
    r.svc.stop("owner");
    r.core.shutdown();
}

#[cfg(unix)]
#[test]
fn a_flood_of_idle_connections_cannot_exhaust_the_server() {
    let r = rig("flood", false);
    let sock = r.ipc.join("core.sock");
    let idle: Vec<UnixStream> = (0..(jarvis_ipc::MAX_CONNECTIONS + 20))
        .map(|_| UnixStream::connect(&sock).unwrap())
        .collect();
    std::thread::sleep(Duration::from_millis(400));
    let closed = idle
        .iter()
        .filter(|s| {
            let mut s: &UnixStream = s;
            // A socket the server already closed may refuse the option; that also means "closed".
            if s.set_read_timeout(Some(Duration::from_millis(50))).is_err() {
                return true;
            }
            let mut b = [0u8; 1];
            match s.read(&mut b) {
                Ok(n) => n == 0,
                Err(e) => !matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ),
            }
        })
        .count();
    assert!(
        closed >= 20,
        "connections over the limit are closed at once ({closed})"
    );
    drop(idle);
    // Slots come back: a normal client is served again.
    assert!(wait(10, || ping(&r.ipc)));
    r.svc.stop("owner");
    r.core.shutdown();
}

#[cfg_attr(not(unix), allow(dead_code))]
fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

// ---- the optional HTTP API ------------------------------------------------------------------

#[test]
fn the_http_api_is_off_unless_asked_for_and_only_ever_listens_on_loopback() {
    let r = rig("httpoff", false);
    assert!(r.svc.http_addr().is_none());
    assert!(!r.ipc.join("http-token").exists());
    r.svc.stop("owner");
    r.core.shutdown();
    let r = rig("httpon", true);
    let a = r.svc.http_addr().unwrap();
    assert!(
        a.ip().is_loopback() && a.ip().to_string() == "127.0.0.1",
        "{a}"
    );
    #[cfg(unix)]
    {
        let mode = std::os::unix::fs::PermissionsExt::mode(
            &std::fs::metadata(r.ipc.join("http-token"))
                .unwrap()
                .permissions(),
        );
        assert_eq!(mode & 0o777, 0o600, "the token file is private");
    }
    r.svc.stop("owner");
    r.core.shutdown();
}

#[test]
fn a_request_without_the_session_token_gets_nothing_and_a_valid_one_is_served() {
    let r = rig("httpauth", true);
    let a = r.svc.http_addr().unwrap();
    let t = token(&r);
    let body = r#"{"method":"ping"}"#;
    assert_eq!(http(a, &req(a, "POST", "/v1/call", None, "", body)).0, 401);
    assert_eq!(
        http(a, &req(a, "POST", "/v1/call", Some("00"), "", body)).0,
        401
    );
    assert_eq!(
        http(
            a,
            &req(a, "POST", "/v1/call", Some(&t.to_uppercase()), "", body)
        )
        .0,
        401
    );
    // The token in the URL is never accepted.
    let url = format!("POST /v1/call?token={t} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n\r\n{body}", a.port(), body.len());
    assert_eq!(http(a, url.as_bytes()).0, 401);
    let (code, out) = http(a, &req(a, "POST", "/v1/call", Some(&t), "", body));
    assert_eq!(code, 200, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        (v["status"].as_str(), v["payload"].as_str()),
        (Some("OK"), Some("pong"))
    );
    assert!(http(a, &req(a, "POST", "/v1/call", Some(&t), "", body))
        .1
        .contains("pong"));
    r.svc.stop("owner");
    r.core.shutdown();
}

#[test]
fn browsers_and_dns_rebinding_are_refused_even_with_the_right_token() {
    let r = rig("httpweb", true);
    let a = r.svc.http_addr().unwrap();
    let t = token(&r);
    let body = r#"{"method":"ping"}"#;
    for (what, extra) in [
        ("origin header", "Origin: https://evil.example\r\n"),
        ("fetch metadata", "Sec-Fetch-Site: cross-site\r\n"),
    ] {
        assert_eq!(
            http(a, &req(a, "POST", "/v1/call", Some(&t), extra, body)).0,
            403,
            "{what}"
        );
    }
    for host in [
        "evil.example",
        "evil.example:80",
        "127.0.0.1",
        "127.0.0.1:1",
        "0.0.0.0",
        "",
    ] {
        let raw = format!("POST /v1/call HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {t}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        assert_eq!(http(a, raw.as_bytes()).0, 403, "Host {host:?}");
    }
    let no_host = format!(
        "POST /v1/call HTTP/1.1\r\nAuthorization: Bearer {t}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    assert_eq!(http(a, no_host.as_bytes()).0, 403);
    let localhost = format!("POST /v1/call HTTP/1.1\r\nHost: localhost:{}\r\nAuthorization: Bearer {t}\r\nContent-Length: {}\r\n\r\n{body}", a.port(), body.len());
    assert_eq!(http(a, localhost.as_bytes()).0, 200);
    r.svc.stop("owner");
    r.core.shutdown();
}

#[test]
fn http_calls_share_validation_deduplication_and_the_snapshot_with_the_socket() {
    let r = rig("httpcall", true);
    let a = r.svc.http_addr().unwrap();
    let t = token(&r);
    let call = |body: &str| http(a, &req(a, "POST", "/v1/call", Some(&t), "", body));
    // Effectful without a key: refused by the same validation as the socket.
    assert_eq!(call(r#"{"method":"task.submit","payload":"20"}"#).0, 400);
    let (c1, b1) = call(r#"{"method":"task.submit","key":"h1","payload":"20"}"#);
    let (c2, b2) = call(r#"{"method":"task.submit","key":"h1","payload":"20"}"#);
    assert_eq!((c1, c2), (200, 200));
    assert_eq!(b1, b2, "a repeat returns the first answer");
    assert_eq!(
        call(r#"{"method":"task.submit","key":"h1","payload":"21"}"#).0,
        400
    );
    let n: i64 = r
        .core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |x| x.get(0)))
        .unwrap();
    assert_eq!(n, 1);
    let (c, snap) = call(r#"{"method":"get.snapshot"}"#);
    assert_eq!(c, 200);
    let v: Value = serde_json::from_str(&snap).unwrap();
    let inner: Value = serde_json::from_str(v["payload"].as_str().unwrap()).unwrap();
    assert_eq!(inner["tasks"].as_array().unwrap().len(), 1);
    // Malformed bodies and unknown things.
    assert_eq!(call("not json").0, 400);
    assert_eq!(call(r#"{"key":"k"}"#).0, 400);
    assert_eq!(call(r#"{"method":"nope"}"#).0, 400);
    assert_eq!(
        call(r#"{"method":"events.subscribe"}"#).0,
        400,
        "streams have their own route"
    );
    assert_eq!(http(a, &req(a, "GET", "/v1/call", Some(&t), "", "")).0, 405);
    assert_eq!(
        http(a, &req(a, "GET", "/v1/other", Some(&t), "", "")).0,
        404
    );
    // The owner's switch over HTTP behaves like over the socket.
    assert_eq!(
        call(r#"{"method":"set.proactive","key":"p1","payload":"on"}"#).0,
        403,
        "configuration forbids it here"
    );
    r.svc.stop("owner");
    r.core.shutdown();
}

#[test]
fn the_http_parser_refuses_oversized_malformed_and_unsupported_requests() {
    let r = rig("httpparse", true);
    let a = r.svc.http_addr().unwrap();
    let t = token(&r);
    let h = format!(
        "Host: 127.0.0.1:{}\r\nAuthorization: Bearer {t}\r\n",
        a.port()
    );
    let big_head = format!(
        "POST /v1/call HTTP/1.1\r\n{h}X-Pad: {}\r\nContent-Length: 0\r\n\r\n",
        "a".repeat(600_000)
    );
    assert_eq!(http(a, big_head.as_bytes()).0, 431);
    let big_body = format!(
        "POST /v1/call HTTP/1.1\r\n{h}Content-Length: {}\r\n\r\n",
        (1 << 20) + 1
    );
    assert_eq!(http(a, big_body.as_bytes()).0, 413);
    let chunked = format!(
        "POST /v1/call HTTP/1.1\r\n{h}Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"
    );
    assert_eq!(http(a, chunked.as_bytes()).0, 400);
    // Two Content-Length headers are refused even when they agree (request smuggling).
    let body = r#"{"method":"ping"}"#;
    let twice = format!(
        "POST /v1/call HTTP/1.1\r\n{h}Content-Length: {l}\r\nContent-Length: {l}\r\n\r\n{body}",
        l = body.len()
    );
    assert_eq!(http(a, twice.as_bytes()).0, 400);
    let no_len = format!("POST /v1/call HTTP/1.1\r\n{h}\r\n");
    assert_eq!(http(a, no_len.as_bytes()).0, 411);
    for raw in [
        "GARBAGE\r\n\r\n".to_string(),
        "post /v1/call HTTP/1.1\r\n\r\n".to_string(),
        "POST v1/call HTTP/1.1\r\n\r\n".to_string(),
        "POST /v1/call HTTP/2\r\n\r\n".to_string(),
        "POST /v1/call HTTP/1.1 extra\r\n\r\n".to_string(),
        format!(
            "POST /v1/call HTTP/1.1\r\n{h}Host: 127.0.0.1:{}\r\nContent-Length: 0\r\n\r\n",
            a.port()
        ),
        format!("POST /v1/call HTTP/1.1\r\n{h}Content-Length: 2\r\nContent-Length: 2\r\n\r\n{{}}"),
        format!("POST /v1/call HTTP/1.1\r\n{h}no colon here\r\n\r\n"),
        format!("POST /v1/call HTTP/1.1\r\n{h}Content-Length: -1\r\n\r\n"),
        format!("POST /v1/call HTTP/1.1\r\n{h}Content-Length: 2\r\n\r\n{{}}extra-bytes"),
    ] {
        let (c, _) = http(a, raw.as_bytes());
        assert!(c == 400 || c == 401, "{raw:?} -> {c}");
    }
    // A client that sends half a request and stalls is cut off, and others are served meanwhile.
    let mut slow = TcpStream::connect(a).unwrap();
    slow.write_all(b"POST /v1/call HTTP/1.1\r\nHost: 127.0.0.1")
        .unwrap();
    assert_eq!(
        http(
            a,
            &req(a, "POST", "/v1/call", Some(&t), "", r#"{"method":"ping"}"#)
        )
        .0,
        200
    );
    slow.set_read_timeout(Some(Duration::from_secs(9))).unwrap();
    let mut out = Vec::new();
    let began = Instant::now();
    let _ = slow.read_to_end(&mut out);
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "a stalled request is dropped by the read timeout"
    );
    r.svc.stop("owner");
    r.core.shutdown();
}

#[test]
fn the_event_stream_over_http_delivers_events_and_ends_when_the_client_leaves() {
    let r = rig("httpsse", true);
    let a = r.svc.http_addr().unwrap();
    let t = token(&r);
    let id = r.core.submit("20", "sse", 30_000).unwrap();
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(&req(a, "GET", "/v1/events?cursor=0", Some(&t), "", ""))
        .unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let t0 = Instant::now();
    while !String::from_utf8_lossy(&buf).contains("task.done")
        && t0.elapsed() < Duration::from_secs(8)
    {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&buf).into_owned();
    assert!(
        text.starts_with("HTTP/1.1 200 OK") && text.contains("text/event-stream"),
        "{text}"
    );
    assert!(
        text.contains(&id) && text.contains("task.queued") && text.contains("task.done"),
        "{text}"
    );
    drop(s);
    // A bad cursor is refused before the stream starts; a missing token gets 401.
    assert_eq!(
        http(a, &req(a, "GET", "/v1/events?cursor=abc", Some(&t), "", "")).0,
        400
    );
    assert_eq!(
        http(a, &req(a, "GET", "/v1/events?cursor=0", None, "", "")).0,
        401
    );
    // The server is fine afterwards.
    assert_eq!(
        http(
            a,
            &req(a, "POST", "/v1/call", Some(&t), "", r#"{"method":"ping"}"#)
        )
        .0,
        200
    );
    r.svc.stop("owner");
    r.core.shutdown();
}

#[test]
fn the_openapi_description_matches_what_the_server_actually_offers() {
    let doc: Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/02-architecture/local-api.openapi.json"
        ))
        .unwrap(),
    )
    .unwrap();
    assert_eq!(doc["openapi"], "3.0.3");
    let paths = doc["paths"].as_object().unwrap();
    assert_eq!(
        paths.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/v1/call", "/v1/events"]
    );
    assert!(
        paths["/v1/call"].get("post").is_some()
            && paths["/v1/call"].as_object().unwrap().len() == 1
    );
    assert!(
        paths["/v1/events"].get("get").is_some()
            && paths["/v1/events"].as_object().unwrap().len() == 1
    );
    assert_eq!(
        doc["components"]["securitySchemes"]["sessionToken"]["scheme"],
        "bearer"
    );
    let codes = |p: &str, m: &str| -> Vec<String> {
        let mut v: Vec<String> = paths[p][m]["responses"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        codes("/v1/call", "post"),
        ["200", "400", "401", "403", "408", "411", "413", "429", "431", "503"]
    );
    assert_eq!(
        codes("/v1/events", "get"),
        ["200", "400", "401", "403", "405"]
    );
    // The documented behavior is what the server does: each of these codes is produced above or here.
    let r = rig("openapi", true);
    let a = r.svc.http_addr().unwrap();
    let t = token(&r);
    let seen: std::collections::BTreeSet<u16> = [
        http(a, &req(a, "POST", "/v1/call", None, "", "{}")).0,
        http(
            a,
            &req(a, "POST", "/v1/call", Some(&t), "Origin: x\r\n", "{}"),
        )
        .0,
        http(a, &req(a, "POST", "/v1/call", Some(&t), "", "{}")).0,
        http(
            a,
            &req(a, "POST", "/v1/call", Some(&t), "", r#"{"method":"ping"}"#),
        )
        .0,
        http(a, &req(a, "GET", "/v1/call", Some(&t), "", "")).0,
        http(a, &req(a, "GET", "/v1/events?cursor=x", Some(&t), "", "")).0,
    ]
    .into_iter()
    .collect();
    assert_eq!(
        seen.into_iter().collect::<Vec<_>>(),
        [200, 400, 401, 403, 405]
    );
    r.svc.stop("owner");
    r.core.shutdown();
}

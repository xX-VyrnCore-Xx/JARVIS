//! Optional local HTTP API for scripts and tools that cannot speak the Unix-socket protocol
//! (REQ-COMMUNICATION-001). Off unless the owner starts it explicitly; it binds `127.0.0.1` only (the
//! address is not configurable), refuses any request that does not carry the session token in an
//! `Authorization: Bearer` header, refuses browsers (an `Origin` or `Sec-Fetch-*` header) and requests
//! whose `Host` is not the loopback address (DNS rebinding), and every call goes through the same
//! request validation and handler as the socket. One request per connection; no chunked bodies.
//!
//! * `POST /v1/call`  body `{"method": "...", "key": "...", "payload": "..."}` returns JSON.
//! * `GET /v1/events?cursor=N` is a Server-Sent Events stream of the event log; closing the
//!   connection cancels it.

use crate::{
    ct_eq, error_response, now_ms, validate_request, Handler, Request, StreamHandler,
    MAX_CONNECTIONS, SCHEMA_MAJOR,
};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MAX_HEAD: usize = 16 * 1024;
const MAX_BODY: usize = 1 << 20;
const READ_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);

pub struct HttpConfig {
    /// 0 picks a free port (tests).
    pub port: u16,
    /// Lower-case hex of the session token.
    pub token_hex: String,
    pub actor: String,
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Bind `127.0.0.1:port` and serve until `stop`. Returns the bound address.
pub fn serve(
    cfg: HttpConfig,
    handler: Arc<Handler>,
    streams: Option<Arc<StreamHandler>>,
    stop: Arc<AtomicBool>,
) -> std::io::Result<SocketAddr> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, cfg.port))?;
    let addr = listener.local_addr()?;
    let cfg = Arc::new(cfg);
    let live = Arc::new(AtomicUsize::new(0));
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(s) = conn else { continue };
            if live.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                live.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let (cfg, h, sh, st, lv) = (
                cfg.clone(),
                handler.clone(),
                streams.clone(),
                stop.clone(),
                live.clone(),
            );
            std::thread::spawn(move || {
                let mut s = s;
                let _ = connection(&mut s, addr.port(), &cfg, &*h, sh.as_deref(), &st);
                finish(&mut s);
                lv.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(addr)
}

struct Head {
    method: String,
    target: String,
    host: Option<String>,
    origin_like: bool,
    bearer: Option<String>,
    content_length: Option<usize>,
    chunked: bool,
    body_start: Vec<u8>,
}

/// `Err((status, reason))` for anything malformed or over a limit.
fn read_head(s: &mut TcpStream) -> Result<Head, (u16, &'static str)> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err((431, "request head too large"));
        }
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => return Err((400, "incomplete request")),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = std::str::from_utf8(&buf[..end]).map_err(|_| (400, "request is not text"))?;
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split(' ');
    let (Some(method), Some(target), Some(ver), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err((400, "bad request line"));
    };
    if !(ver == "HTTP/1.1" || ver == "HTTP/1.0")
        || !target.starts_with('/')
        || target.len() > 2048
        || target.chars().any(|c| c.is_control() || c == ' ')
        || method.is_empty()
        || !method.chars().all(|c| c.is_ascii_uppercase())
    {
        return Err((400, "bad request line"));
    }
    let mut h = Head {
        method: method.into(),
        target: target.into(),
        host: None,
        origin_like: false,
        bearer: None,
        content_length: None,
        chunked: false,
        body_start: buf[end + 4..].to_vec(),
    };
    for l in lines {
        let Some((name, value)) = l.split_once(':') else {
            return Err((400, "bad header"));
        };
        let (name, value) = (name.to_ascii_lowercase(), value.trim());
        match name.as_str() {
            "host" => {
                if h.host.replace(value.into()).is_some() {
                    return Err((400, "duplicate Host"));
                }
            }
            "origin" => h.origin_like = true,
            n if n.starts_with("sec-fetch-") => h.origin_like = true,
            "authorization" => {
                if h.bearer.is_some() {
                    return Err((400, "duplicate Authorization"));
                }
                h.bearer = Some(value.strip_prefix("Bearer ").unwrap_or("").to_string());
            }
            "content-length" => {
                if h.content_length.is_some() {
                    return Err((400, "duplicate Content-Length"));
                }
                h.content_length = Some(value.parse().map_err(|_| (400, "bad Content-Length"))?);
            }
            "transfer-encoding" => h.chunked = true,
            _ => {}
        }
    }
    Ok(h)
}

fn status_line(code: u16) -> &'static str {
    match code {
        200 => "200 OK",
        400 => "400 Bad Request",
        401 => "401 Unauthorized",
        403 => "403 Forbidden",
        404 => "404 Not Found",
        405 => "405 Method Not Allowed",
        408 => "408 Request Timeout",
        411 => "411 Length Required",
        413 => "413 Payload Too Large",
        429 => "429 Too Many Requests",
        431 => "431 Request Header Fields Too Large",
        503 => "503 Service Unavailable",
        _ => "500 Internal Server Error",
    }
}

fn reply(s: &mut TcpStream, code: u16, body: &str, extra: &str) -> std::io::Result<()> {
    write!(
        s,
        "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n{extra}\r\n{body}",
        status_line(code),
        body.len()
    )
}

fn problem(s: &mut TcpStream, code: u16, why: &str) -> std::io::Result<()> {
    let extra = if code == 401 {
        "WWW-Authenticate: Bearer\r\n"
    } else {
        ""
    };
    reply(
        s,
        code,
        &serde_json::json!({"status": "ERROR", "message": why}).to_string(),
        extra,
    )
}

fn http_code(status: &str) -> u16 {
    match status {
        "OK" => 200,
        "INVALID_ARGUMENT" => 400,
        "PERMISSION_DENIED" => 403,
        "DEADLINE_EXCEEDED" => 408,
        "RESOURCE_EXHAUSTED" => 429,
        _ => 503,
    }
}

/// Close politely: send our side's end-of-stream, then read (and discard) what the peer was still
/// sending for a moment, so that closing with unread data does not reset the connection and destroy
/// the answer we just wrote.
fn finish(s: &mut TcpStream) {
    let _ = s.flush();
    let _ = s.shutdown(std::net::Shutdown::Write);
    let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
    let mut sink = [0u8; 8192];
    let mut total = 0usize;
    while total < 2 * MAX_BODY {
        match s.read(&mut sink) {
            Ok(0) | Err(_) => break,
            Ok(n) => total += n,
        }
    }
}

fn connection(
    s: &mut TcpStream,
    port: u16,
    cfg: &HttpConfig,
    h: &Handler,
    streams: Option<&StreamHandler>,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    s.set_read_timeout(Some(READ_TIMEOUT))?;
    s.set_write_timeout(Some(WRITE_TIMEOUT))?;
    let head = match read_head(s) {
        Ok(h) => h,
        Err((c, w)) => return problem(s, c, w),
    };
    // Browsers and rebinding attacks first, then the token, then the route.
    let host_ok = head
        .host
        .as_deref()
        .is_some_and(|x| x == format!("127.0.0.1:{port}") || x == format!("localhost:{port}"));
    if !host_ok || head.origin_like {
        return problem(s, 403, "request refused");
    }
    let authed = head
        .bearer
        .as_deref()
        .is_some_and(|b| ct_eq(b.as_bytes(), cfg.token_hex.as_bytes()));
    if !authed {
        return problem(s, 401, "a session token is required");
    }
    let (path, query) = head
        .target
        .split_once('?')
        .unwrap_or((head.target.as_str(), ""));
    match (head.method.as_str(), path) {
        ("POST", "/v1/call") => call(s, &head, cfg, h),
        ("GET", "/v1/events") => events(s, query, cfg, streams, stop),
        (_, "/v1/call" | "/v1/events") => problem(s, 405, "method not allowed"),
        _ => problem(s, 404, "not found"),
    }
}

fn request_for(cfg: &HttpConfig, method: &str, key: &str, payload: Vec<u8>) -> Request {
    Request {
        request_id: jarvis_contracts::new_uuid(),
        schema_version: SCHEMA_MAJOR,
        actor_id: cfg.actor.clone(),
        deadline_unix_ms: now_ms() + 10_000,
        idempotency_key: key.into(),
        method: method.into(),
        payload,
    }
}

fn call(s: &mut TcpStream, head: &Head, cfg: &HttpConfig, h: &Handler) -> std::io::Result<()> {
    if head.chunked {
        return problem(s, 400, "chunked bodies are not supported");
    }
    let Some(len) = head.content_length else {
        return problem(s, 411, "Content-Length is required");
    };
    if len > MAX_BODY {
        return problem(s, 413, "body too large");
    }
    let mut body = head.body_start.clone();
    if body.len() > len {
        return problem(s, 400, "body longer than Content-Length");
    }
    let mut chunk = [0u8; 4096];
    while body.len() < len {
        match s.read(&mut chunk) {
            Ok(0) | Err(_) => return problem(s, 400, "incomplete body"),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&body) else {
        return problem(s, 400, "body is not JSON");
    };
    let (Some(method), key, payload) = (
        v["method"].as_str(),
        v["key"].as_str().unwrap_or(""),
        v["payload"].as_str().unwrap_or(""),
    ) else {
        return problem(s, 400, "method is required");
    };
    if method.starts_with("events.") || method.starts_with("stream.") {
        return problem(s, 400, "use GET /v1/events for streams");
    }
    let req = request_for(cfg, method, key, payload.as_bytes().to_vec());
    let resp = match validate_request(&req, now_ms(), &cfg.actor).and_then(|()| h(&req)) {
        Ok(p) => serde_json::json!({"status": "OK", "payload": String::from_utf8_lossy(&p)}),
        Err(e) => {
            let r = error_response(&req.request_id, &e);
            return reply(
                s,
                http_code(&r.status),
                &serde_json::json!({"status": r.status, "message": r.message, "trace_id": r.trace_id, "retryable": r.retryable}).to_string(),
                "",
            );
        }
    };
    reply(s, 200, &resp.to_string(), "")
}

fn events(
    s: &mut TcpStream,
    query: &str,
    cfg: &HttpConfig,
    streams: Option<&StreamHandler>,
    stop: &AtomicBool,
) -> std::io::Result<()> {
    let Some(sh) = streams else {
        return problem(s, 404, "streams are not available");
    };
    let cursor = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("cursor="))
        .unwrap_or("0");
    if cursor.is_empty() || cursor.len() > 18 || !cursor.chars().all(|c| c.is_ascii_digit()) {
        return problem(s, 400, "cursor must be a number");
    }
    let req = request_for(cfg, "events.subscribe", "", cursor.as_bytes().to_vec());
    if let Err(e) = validate_request(&req, now_ms(), &cfg.actor) {
        return problem(s, http_code(e.code.as_str()), &e.message);
    }
    s.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
    )?;
    let mut broken = false;
    let mut emit = |payload: Vec<u8>| {
        let ok = write!(s, "data: {}\n\n", String::from_utf8_lossy(&payload))
            .and_then(|()| s.flush())
            .is_ok();
        broken |= !ok;
        ok
    };
    let result = sh(&req, &mut emit, &|| stop.load(Ordering::SeqCst));
    if let (false, Err(e)) = (broken, result) {
        let _ = write!(
            s,
            "event: error\ndata: {}\n\n",
            serde_json::json!({"status": e.code.as_str(), "message": e.message})
        );
    }
    Ok(())
}

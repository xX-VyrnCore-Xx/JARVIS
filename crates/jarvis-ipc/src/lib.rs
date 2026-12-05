//! Authenticated local IPC (REQ-COMMUNICATION-001) and request contract (REQ-COMMUNICATION-003).
//!
//! Transport: a Unix domain socket in a 0700 directory with the peer's user id checked (Unix), or a
//! named pipe open to the current user only (Windows), see `transport`; session token in a private
//! file, handshake before any request, length-prefixed Protocol Buffers frames. Peer-uid verification and the
//! Tokio runtime arrive with the System Core slice; this layer is blocking std I/O by design.

pub mod http;
mod transport;

pub use transport::peer_uid;

/// Files and folders only the owner can read. On Unix that is mode 0700 / 0600; on Windows the item
/// keeps the access list it inherits from its parent, which under the user profile names the user
/// (a stricter list is a later step, see docs/06-platforms/WINDOWS.md).
pub mod private_fs {
    use std::io::Write;
    use std::path::Path;

    /// Creates `dir` and any missing parents, owner only (an existing `dir` is tightened too).
    pub fn create_dir_all(dir: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        }
        #[cfg(not(unix))]
        {
            std::fs::create_dir_all(dir)
        }
    }

    /// Creates one new `dir` (its parent must exist), owner only; it is an error if it exists.
    pub fn create_dir(dir: &Path) -> std::io::Result<()> {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut b = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.create(dir)
    }

    /// Writes a new file, owner only. It is an error if the file already exists.
    pub fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        o.open(path)?.write_all(bytes)
    }
}
use transport::{Listener, Stream};

use jarvis_contracts::{new_trace_id, ErrorCode, JarvisError};
use prost::Message;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Supported schema major version.
pub const SCHEMA_MAJOR: u32 = 1;
const MAX_FRAME: usize = 1 << 20;

#[derive(Clone, PartialEq, Message)]
pub struct Hello {
    #[prost(bytes = "vec", tag = "1")]
    pub token: Vec<u8>,
    #[prost(uint32, tag = "2")]
    pub schema_version: u32,
}

#[derive(Clone, PartialEq, Message)]
pub struct Request {
    #[prost(string, tag = "1")]
    pub request_id: String,
    #[prost(uint32, tag = "2")]
    pub schema_version: u32,
    #[prost(string, tag = "3")]
    pub actor_id: String,
    #[prost(uint64, tag = "4")]
    pub deadline_unix_ms: u64,
    #[prost(string, tag = "5")]
    pub idempotency_key: String,
    #[prost(string, tag = "6")]
    pub method: String,
    #[prost(bytes = "vec", tag = "7")]
    pub payload: Vec<u8>,
}

#[derive(Clone, PartialEq, Message)]
pub struct Response {
    #[prost(string, tag = "1")]
    pub request_id: String,
    #[prost(string, tag = "2")]
    pub status: String,
    #[prost(bool, tag = "3")]
    pub retryable: bool,
    #[prost(string, tag = "4")]
    pub trace_id: String,
    #[prost(string, tag = "5")]
    pub message: String,
    #[prost(bytes = "vec", tag = "6")]
    pub payload: Vec<u8>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn err(code: ErrorCode, msg: &str) -> JarvisError {
    JarvisError::new(code, msg)
}

/// Methods with side effects must carry an idempotency key.
fn is_effectful(method: &str) -> bool {
    !(method.starts_with("get")
        || method == "ping"
        || method.starts_with("events.")
        || method.starts_with("stream."))
}

/// Trust-boundary validation of the common request contract.
pub fn validate_request(r: &Request, now_ms: u64, session_actor: &str) -> Result<(), JarvisError> {
    if r.schema_version != SCHEMA_MAJOR {
        return Err(err(
            ErrorCode::InvalidArgument,
            "unsupported schema major version",
        ));
    }
    if r.request_id.is_empty() || r.method.is_empty() {
        return Err(err(
            ErrorCode::InvalidArgument,
            "request_id and method are required",
        ));
    }
    if r.actor_id != session_actor {
        return Err(err(
            ErrorCode::PermissionDenied,
            "actor_id does not match authenticated session",
        ));
    }
    if r.deadline_unix_ms == 0 {
        return Err(err(ErrorCode::InvalidArgument, "deadline is required"));
    }
    if r.deadline_unix_ms <= now_ms {
        return Err(err(ErrorCode::DeadlineExceeded, "deadline already expired"));
    }
    if is_effectful(&r.method) && r.idempotency_key.is_empty() {
        return Err(err(
            ErrorCode::InvalidArgument,
            "effectful request requires idempotency_key",
        ));
    }
    Ok(())
}

pub fn error_response(request_id: &str, e: &JarvisError) -> Response {
    Response {
        request_id: request_id.into(),
        status: e.code.as_str().into(),
        retryable: matches!(
            e.code,
            ErrorCode::ResourceExhausted | ErrorCode::DeadlineExceeded
        ),
        trace_id: e.trace_id.clone(),
        message: e.message.clone(),
        payload: vec![],
    }
}

/// Runs one stream on this connection. A reader thread watches for `stream.cancel` and for the peer
/// going away; the handler is asked to stop in either case. Writes happen only here, with a timeout,
/// so a consumer that stops reading is dropped instead of making the server buffer without bound.
fn run_stream(
    s: &mut Stream,
    req: &Request,
    sh: &StreamHandler,
    server_stop: &AtomicBool,
) -> std::io::Result<()> {
    let cancel = Arc::new(AtomicBool::new(false));
    let gone = Arc::new(AtomicBool::new(false));
    let mut rs = s.try_clone()?;
    rs.set_read_timeout(None)?;
    s.set_write_timeout(Some(STREAM_WRITE_TIMEOUT))?;
    let (c2, g2) = (cancel.clone(), gone.clone());
    let reader = std::thread::spawn(move || {
        loop {
            match read_frame::<Request>(&mut rs) {
                Ok(r) if r.method == "stream.cancel" => {
                    c2.store(true, Ordering::SeqCst);
                    return;
                }
                Ok(_) => {} // other requests are not accepted while a stream is open
                Err(_) => {
                    g2.store(true, Ordering::SeqCst);
                    return;
                }
            }
        }
    });
    let stop = || {
        cancel.load(Ordering::SeqCst)
            || gone.load(Ordering::SeqCst)
            || server_stop.load(Ordering::SeqCst)
    };
    let mut dropped = false;
    let mut emit = |payload: Vec<u8>| {
        let ok = write_frame(
            s,
            &Response {
                request_id: req.request_id.clone(),
                status: "OK".into(),
                trace_id: new_trace_id(),
                payload,
                ..Default::default()
            },
        )
        .is_ok();
        dropped |= !ok;
        ok
    };
    let result = sh(req, &mut emit, &stop);
    let mut final_frame = match result {
        Ok(()) => Response {
            request_id: req.request_id.clone(),
            status: "OK".into(),
            trace_id: new_trace_id(),
            message: "end".into(),
            ..Default::default()
        },
        Err(e) => error_response(&req.request_id, &e),
    };
    if dropped {
        final_frame.message = "dropped".into();
    }
    let wrote = !gone.load(Ordering::SeqCst) && !dropped && write_frame(s, &final_frame).is_ok();
    s.set_write_timeout(None)?;
    if !cancel.load(Ordering::SeqCst) {
        // The peer went away, the server is stopping, the stream failed or ended on its own: this
        // connection is finished (the reader is still blocked on it).
        let _ = s.shutdown(std::net::Shutdown::Both);
    }
    let _ = reader.join();
    if !wrote || gone.load(Ordering::SeqCst) || dropped {
        return Err(std::io::Error::other("stream ended"));
    }
    if cancel.load(Ordering::SeqCst) {
        s.set_read_timeout(Some(IDLE_TIMEOUT))?;
        return Ok(());
    }
    Err(std::io::Error::other("stream ended"))
}

fn write_frame<M: Message>(s: &mut Stream, m: &M) -> std::io::Result<()> {
    let b = m.encode_to_vec();
    s.write_all(&u32::try_from(b.len()).unwrap_or(u32::MAX).to_be_bytes())?;
    s.write_all(&b)
}

fn read_frame<M: Message + Default>(s: &mut Stream) -> std::io::Result<M> {
    let mut len = [0u8; 4];
    s.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if n > MAX_FRAME {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut buf = vec![0u8; n];
    s.read_exact(&mut buf)?;
    M::decode(buf.as_slice()).map_err(std::io::Error::other)
}

fn random_token() -> std::io::Result<Vec<u8>> {
    transport::random_bytes(32)
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub type Handler = dyn Fn(&Request) -> Result<Vec<u8>, JarvisError> + Send + Sync;

/// Produces a stream: calls `emit` with each payload (it returns `false` when the client is gone or
/// too slow) and returns when `stop()` is true or the stream ends. Methods starting with
/// `events.` are routed here; the client ends one with a `stream.cancel` request.
pub type StreamHandler = dyn Fn(&Request, &mut dyn FnMut(Vec<u8>) -> bool, &dyn Fn() -> bool) -> Result<(), JarvisError>
    + Send
    + Sync;

/// How long a stream write may make no progress before the consumer is considered too slow and
/// dropped. A write that moved some bytes returns early, so a consumer that stops reading is cut off
/// after about twice this.
/// A silent authenticated connection is closed after this long (the handshake itself gets 5 s).
const IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(300);

const STREAM_WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);

pub struct Server {
    dir: PathBuf,
    listener: Listener,
    token: Vec<u8>,
    actor: String,
    allowed_uid: u32,
}

/// Connections served at once; further ones are closed at once so a flood cannot exhaust threads.
pub const MAX_CONNECTIONS: usize = 64;

impl Server {
    /// Creates `dir` (0700), a 0600 token file and the socket. The single authorised actor is `actor`.
    pub fn bind(dir: &Path, actor: &str) -> std::io::Result<Self> {
        transport::create_private_dir(dir)?;
        let token = random_token()?;
        transport::write_private_file(&dir.join("token"), &token)?;
        let listener = Listener::bind(dir)?;
        Ok(Self {
            dir: dir.into(),
            listener,
            token,
            actor: actor.into(),
            allowed_uid: transport::current_uid(),
        })
    }

    /// Only this user may connect (default: the user running the server). Used by tests to prove
    /// that a peer with another uid is refused.
    pub fn with_allowed_uid(mut self, uid: u32) -> Self {
        self.allowed_uid = uid;
        self
    }

    pub fn token(&self) -> &[u8] {
        &self.token
    }

    pub fn actor(&self) -> &str {
        &self.actor
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Serve connections until `stop` is set (checked between accepts; use `Client::connect` to wake it).
    pub fn serve(&self, handler: Arc<Handler>, stop: Arc<AtomicBool>) {
        self.serve_streams(handler, None, stop);
    }

    /// Like [`Server::serve`], with a handler for `events.*` stream methods.
    pub fn serve_streams(
        &self,
        handler: Arc<Handler>,
        streams: Option<Arc<StreamHandler>>,
        stop: Arc<AtomicBool>,
    ) {
        let live = Arc::new(AtomicUsize::new(0));
        for conn in self.listener.incoming() {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(mut s) = conn else { continue };
            // Authorization by peer identity comes before anything is read from the connection.
            if peer_uid(&s) != Some(self.allowed_uid) {
                continue; // dropped: the peer learns nothing
            }
            if live.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                live.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let (token, actor, h) = (self.token.clone(), self.actor.clone(), handler.clone());
            let (sh, st, lv) = (streams.clone(), stop.clone(), live.clone());
            std::thread::spawn(move || {
                let _ = handle(&mut s, &token, &actor, &*h, sh.as_deref(), &st);
                lv.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }
}

fn handle(
    s: &mut Stream,
    token: &[u8],
    actor: &str,
    h: &Handler,
    streams: Option<&StreamHandler>,
    server_stop: &AtomicBool,
) -> std::io::Result<()> {
    s.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    // 1. Authenticate before looking at anything else.
    let hello: Hello = read_frame(s)?;
    if !ct_eq(&hello.token, token) {
        return write_frame(
            s,
            &error_response(
                "",
                &err(ErrorCode::PermissionDenied, "unauthenticated peer"),
            ),
        );
    }
    if hello.schema_version != SCHEMA_MAJOR {
        return write_frame(
            s,
            &error_response(
                "",
                &err(
                    ErrorCode::InvalidArgument,
                    "unsupported schema major version",
                ),
            ),
        );
    }
    write_frame(
        s,
        &Response {
            status: "OK".into(),
            trace_id: new_trace_id(),
            ..Default::default()
        },
    )?;
    // 2. Requests.
    s.set_read_timeout(Some(IDLE_TIMEOUT))?;
    while let Ok(req) = read_frame::<Request>(s) {
        if req.method.starts_with("events.") {
            match (validate_request(&req, now_ms(), actor), streams) {
                (Ok(()), Some(sh)) => {
                    run_stream(s, &req, sh, server_stop)?;
                    continue;
                }
                (Err(e), _) => write_frame(s, &error_response(&req.request_id, &e))?,
                (Ok(()), None) => write_frame(
                    s,
                    &error_response(
                        &req.request_id,
                        &err(ErrorCode::InvalidArgument, "unknown method"),
                    ),
                )?,
            }
            continue;
        }
        let resp = match validate_request(&req, now_ms(), actor).and_then(|()| h(&req)) {
            Ok(payload) => Response {
                request_id: req.request_id.clone(),
                status: "OK".into(),
                trace_id: new_trace_id(),
                payload,
                ..Default::default()
            },
            Err(e) => error_response(&req.request_id, &e),
        };
        write_frame(s, &resp)?;
    }
    Ok(())
}

pub struct Client {
    stream: Stream,
    pub actor: String,
}

impl Client {
    /// Connect and authenticate with the token found in `dir`.
    pub fn connect(dir: &Path, actor: &str) -> Result<Self, JarvisError> {
        let token = fs::read(dir.join("token"))
            .map_err(|_| err(ErrorCode::PermissionDenied, "cannot read session token"))?;
        Self::connect_with(dir, actor, token, SCHEMA_MAJOR)
    }

    pub fn connect_with(
        dir: &Path,
        actor: &str,
        token: Vec<u8>,
        major: u32,
    ) -> Result<Self, JarvisError> {
        let io = |_| err(ErrorCode::CapabilityUnavailable, "core not reachable");
        let mut stream = transport::connect(dir).map_err(io)?;
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .map_err(io)?;
        write_frame(
            &mut stream,
            &Hello {
                token,
                schema_version: major,
            },
        )
        .map_err(io)?;
        let ack: Response = read_frame(&mut stream).map_err(io)?;
        if ack.status != "OK" {
            let code = ErrorCode::ALL
                .iter()
                .copied()
                .find(|c| c.as_str() == ack.status)
                .unwrap_or(ErrorCode::PermissionDenied);
            return Err(JarvisError {
                code,
                message: ack.message,
                trace_id: ack.trace_id,
            });
        }
        Ok(Self {
            stream,
            actor: actor.into(),
        })
    }

    pub fn call(&mut self, req: &Request) -> Result<Response, JarvisError> {
        let io = |_| err(ErrorCode::CapabilityUnavailable, "connection lost");
        write_frame(&mut self.stream, req).map_err(io)?;
        read_frame(&mut self.stream).map_err(io)
    }

    /// Start a stream (`events.subscribe`): the server then pushes frames until the stream ends,
    /// is cancelled with [`Client::cancel_stream`], or this connection closes.
    pub fn subscribe(&mut self, req: &Request) -> Result<(), JarvisError> {
        write_frame(&mut self.stream, req)
            .map_err(|_| err(ErrorCode::CapabilityUnavailable, "connection lost"))
    }

    /// Next frame of an open stream. A frame whose `message` is `end` closes the stream.
    pub fn next_frame(&mut self) -> Result<Response, JarvisError> {
        read_frame(&mut self.stream)
            .map_err(|_| err(ErrorCode::CapabilityUnavailable, "stream interrupted"))
    }

    pub fn set_read_timeout(&mut self, d: Option<std::time::Duration>) {
        let _ = self.stream.set_read_timeout(d);
    }

    /// Ask the server to end the open stream; read frames until one with `message == "end"`.
    pub fn cancel_stream(&mut self) -> Result<(), JarvisError> {
        let r = request("cancel", &self.actor, "stream.cancel", "", 5_000);
        write_frame(&mut self.stream, &r)
            .map_err(|_| err(ErrorCode::CapabilityUnavailable, "connection lost"))
    }

    /// Send without handshake-less shortcuts: used by tests to prove unauthenticated peers get nothing.
    pub fn raw_stream(dir: &Path) -> std::io::Result<Stream> {
        transport::connect(dir)
    }
}

pub fn request(id: &str, actor: &str, method: &str, key: &str, deadline_in_ms: i64) -> Request {
    let now = i64::try_from(now_ms()).unwrap_or(i64::MAX);
    Request {
        request_id: id.into(),
        schema_version: SCHEMA_MAJOR,
        actor_id: actor.into(),
        deadline_unix_ms: u64::try_from(now + deadline_in_ms).unwrap_or(0),
        idempotency_key: key.into(),
        method: method.into(),
        payload: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::AtomicUsize;

    fn tmpdir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("jipc-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    /// Spawns a server whose handler counts invocations.
    fn spawn(tag: &str) -> (PathBuf, Arc<AtomicUsize>, Arc<AtomicBool>) {
        let dir = tmpdir(tag);
        let server = Server::bind(&dir, "owner").unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (c, st) = (calls.clone(), stop.clone());
        std::thread::spawn(move || {
            server.serve(
                Arc::new(move |r: &Request| {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(r.method.clone().into_bytes())
                }),
                st,
            );
        });
        (dir, calls, stop)
    }

    #[cfg(unix)]
    #[test]
    fn test_communication_001_a_peer_with_another_uid_is_refused_before_anything_is_read() {
        let dir = tmpdir("uid");
        let me = transport::current_uid();
        let server = Server::bind(&dir, "owner")
            .unwrap()
            .with_allowed_uid(me + 1);
        let calls = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (c, st) = (calls.clone(), stop.clone());
        std::thread::spawn(move || {
            server.serve(
                Arc::new(move |_r: &Request| {
                    c.fetch_add(1, Ordering::SeqCst);
                    Ok(vec![])
                }),
                st,
            );
        });
        // Same machine, same user, but the server expects another uid: dropped without a word.
        assert!(Client::connect(&dir, "owner").is_err());
        let mut raw = Client::raw_stream(&dir).unwrap();
        raw.set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let mut b = [0u8; 1];
        assert!(
            matches!(raw.read(&mut b), Ok(0) | Err(_)),
            "nothing is sent to an unauthorised peer"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        // And the right uid is served.
        let dir2 = tmpdir("uid-ok");
        let server = Server::bind(&dir2, "owner").unwrap().with_allowed_uid(me);
        let stop2 = Arc::new(AtomicBool::new(false));
        let st2 = stop2.clone();
        std::thread::spawn(move || server.serve(Arc::new(|_r: &Request| Ok(b"x".to_vec())), st2));
        assert!(Client::connect(&dir2, "owner").is_ok());
        assert_eq!(peer_uid(&Client::raw_stream(&dir2).unwrap()), Some(me));
    }

    #[test]
    fn test_communication_003_validate_rejects_bad_contract() {
        let now = now_ms();
        let ok = request("r1", "owner", "ping", "", 5_000);
        assert!(validate_request(&ok, now, "owner").is_ok());

        let mut r = ok.clone();
        r.schema_version = 2;
        assert_eq!(
            validate_request(&r, now, "owner").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        r.schema_version = 0;
        assert!(validate_request(&r, now, "owner").is_err());

        let expired = request("r2", "owner", "ping", "", -1);
        assert_eq!(
            validate_request(&expired, now_ms(), "owner")
                .unwrap_err()
                .code,
            ErrorCode::DeadlineExceeded
        );

        let mut r = ok.clone();
        r.deadline_unix_ms = 0;
        assert_eq!(
            validate_request(&r, now, "owner").unwrap_err().code,
            ErrorCode::InvalidArgument
        );

        let mut r = ok.clone();
        r.request_id.clear();
        assert!(validate_request(&r, now, "owner").is_err());

        let effect = request("r3", "owner", "task.create", "", 5_000);
        assert_eq!(
            validate_request(&effect, now, "owner").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        let effect = request("r3", "owner", "task.create", "k1", 5_000);
        assert!(validate_request(&effect, now, "owner").is_ok());

        let spoof = request("r4", "mallory", "ping", "", 5_000);
        assert_eq!(
            validate_request(&spoof, now, "owner").unwrap_err().code,
            ErrorCode::PermissionDenied
        );
    }

    #[test]
    fn test_communication_003_wire_format_matches_golden() {
        let r = Request {
            request_id: "req-demo".into(),
            schema_version: 1,
            actor_id: "owner".into(),
            deadline_unix_ms: 1_893_456_000_000,
            idempotency_key: "demo-1".into(),
            method: "task.create".into(),
            payload: b"hi".to_vec(),
        };
        let hex: String = r
            .encode_to_vec()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let golden = include_str!("../../../protocols/envelope.v1.golden.hex").trim();
        assert_eq!(
            hex, golden,
            "envelope v1 wire format changed: needs a new major version"
        );
    }

    #[test]
    fn test_communication_001_authenticated_peer_round_trip() {
        let (dir, calls, stop) = spawn("ok");
        let mut c = Client::connect(&dir, "owner").unwrap();
        let resp = c.call(&request("a", "owner", "ping", "", 5_000)).unwrap();
        assert_eq!(resp.status, "OK");
        assert_eq!(resp.payload, b"ping");
        assert!(!resp.trace_id.is_empty());
        // Contract errors surface as typed responses with trace ids, handler not invoked.
        let before = calls.load(Ordering::SeqCst);
        let late = c.call(&request("b", "owner", "ping", "", -10)).unwrap();
        assert_eq!(late.status, "DEADLINE_EXCEEDED");
        assert!(late.retryable && !late.trace_id.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), before);
        stop.store(true, Ordering::SeqCst);
        let _ = Client::connect(&dir, "owner");
    }

    #[test]
    fn test_communication_001_unauthenticated_and_incompatible_peers_rejected() {
        let (dir, calls, stop) = spawn("bad");
        // Wrong token.
        let e = Client::connect_with(&dir, "owner", vec![0u8; 32], SCHEMA_MAJOR)
            .err()
            .unwrap();
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        // Right token, incompatible major.
        let token = fs::read(dir.join("token")).unwrap();
        let e = Client::connect_with(&dir, "owner", token, 2).err().unwrap();
        assert_eq!(e.code, ErrorCode::InvalidArgument);
        // Skipping the handshake: a bare Request is not a valid Hello and gets no handler access.
        let mut raw = Client::raw_stream(&dir).unwrap();
        raw.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        write_frame(&mut raw, &request("x", "owner", "ping", "", 5_000)).unwrap();
        let mut buf = Vec::new();
        let _ = raw.read_to_end(&mut buf);
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "handler must never run for unauthenticated peers"
        );
        stop.store(true, Ordering::SeqCst);
        let _ = Client::connect(&dir, "owner");
    }

    #[cfg(unix)]
    #[test]
    fn test_communication_001_private_permissions() {
        let (dir, _calls, stop) = spawn("perm");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("token")), 0o600);
        assert_eq!(mode(&dir.join("core.sock")), 0o600);
        stop.store(true, Ordering::SeqCst);
        let _ = Client::connect(&dir, "owner");
    }

    #[test]
    fn oversize_frame_is_rejected() {
        let (dir, _calls, stop) = spawn("big");
        let mut raw = Client::raw_stream(&dir).unwrap();
        // Before sending: once the server has rejected the frame it closes the connection, and macOS
        // refuses to set a timeout on a socket whose peer is gone (EINVAL).
        raw.set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        raw.write_all(&u32::MAX.to_be_bytes()).unwrap();
        let mut buf = Vec::new();
        let _ = raw.read_to_end(&mut buf);
        assert!(buf.is_empty());
        stop.store(true, Ordering::SeqCst);
        let _ = Client::connect(&dir, "owner");
    }
}

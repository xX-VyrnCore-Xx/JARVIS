//! Screen and accessibility perception (REQ-AMBIENT-ASSISTANT-002, core side). What is on the screen
//! comes from a helper process as bytes in the wire format below; this module decides whether any of it
//! may be used. Every frame is untrusted input twice over: it comes from outside the core, and its
//! content is other people's text, so it is checked and filtered here whatever the helper claims to have
//! done, it can never authorize an action, and it is never stored.
//!
//! A capture needs a live permission (the gate in [`crate::capture`]) **and** a single-use consent for
//! this session and this target, which only the owner can create.

use crate::capture::{CaptureSource, Poll};
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::classify::{Class, Classifier};
use jarvis_security::policy::Provenance;
use serde_json::json;
use std::collections::VecDeque;
use std::io::Read as _;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAGIC: &[u8; 4] = b"JSF1";
pub const MAX_IMAGE: usize = 4 << 20;
pub const MAX_TEXT_BODY: usize = 256 << 10;
pub const MAX_ELEMENTS: usize = 2_000;
pub const MAX_RING: usize = 32;
pub const CONSENT_TTL_MS: i64 = 60_000;
/// Roles whose value is never passed on.
pub const SECRET_ROLES: &[&str] = &["AXSecureTextField", "AXPasswordField"];

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub role: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// The accessibility text of a window.
    Text(Vec<Element>),
    /// A PNG of a window or the display.
    Image(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenFrame {
    pub seq: u64,
    pub t_ms: u64,
    pub app: String,
    pub title: String,
    pub content: Content,
}

impl ScreenFrame {
    /// Screen content is other people's text: it never authorizes anything.
    pub const fn provenance(&self) -> Provenance {
        Provenance::Untrusted
    }

    /// `JSF1` | seq u64 | time u64 | kind u8 (1 text, 2 image) | app len u16 | app | title len u16 | title |
    /// body len u32 | body (a JSON array of `{role, value}` for text, PNG bytes for an image); little endian.
    pub fn encode(&self) -> Vec<u8> {
        let (kind, body) = match &self.content {
            Content::Text(els) => (
                1u8,
                json!(els
                    .iter()
                    .map(|e| json!({"role": e.role, "value": e.value}))
                    .collect::<Vec<_>>())
                .to_string()
                .into_bytes(),
            ),
            Content::Image(b) => (2u8, b.clone()),
        };
        let mut o = Vec::with_capacity(32 + body.len());
        o.extend_from_slice(MAGIC);
        o.extend_from_slice(&self.seq.to_le_bytes());
        o.extend_from_slice(&self.t_ms.to_le_bytes());
        o.push(kind);
        o.extend_from_slice(&(self.app.len() as u16).to_le_bytes());
        o.extend_from_slice(self.app.as_bytes());
        o.extend_from_slice(&(self.title.len() as u16).to_le_bytes());
        o.extend_from_slice(self.title.as_bytes());
        o.extend_from_slice(&(body.len() as u32).to_le_bytes());
        o.extend_from_slice(&body);
        o
    }

    /// Strict: every length is checked against the bytes and against its limit before it is used.
    pub fn decode(b: &[u8]) -> Result<Self, JarvisError> {
        let mut r = Reader { b, at: 0 };
        if r.take(4)? != MAGIC {
            return Err(bad("not a screen frame"));
        }
        let seq = u64::from_le_bytes(r.take(8)?.try_into().map_err(|_| bad("short"))?);
        let t_ms = u64::from_le_bytes(r.take(8)?.try_into().map_err(|_| bad("short"))?);
        let kind = r.take(1)?[0];
        let app_len = usize::from(u16::from_le_bytes(
            r.take(2)?.try_into().map_err(|_| bad("short"))?,
        ));
        if app_len > 256 {
            return Err(bad("the application name is too long"));
        }
        let app = String::from_utf8(r.take(app_len)?.to_vec())
            .map_err(|_| bad("the application name is not text"))?;
        let title_len = usize::from(u16::from_le_bytes(
            r.take(2)?.try_into().map_err(|_| bad("short"))?,
        ));
        if title_len > 512 {
            return Err(bad("the title is too long"));
        }
        let title = String::from_utf8(r.take(title_len)?.to_vec())
            .map_err(|_| bad("the title is not text"))?;
        let body_len =
            u32::from_le_bytes(r.take(4)?.try_into().map_err(|_| bad("short"))?) as usize;
        let limit = if kind == 2 { MAX_IMAGE } else { MAX_TEXT_BODY };
        if body_len == 0 || body_len > limit {
            return Err(bad("the frame body is empty or too large"));
        }
        let body = r.take(body_len)?;
        if r.at != b.len() {
            return Err(bad("the frame has trailing bytes"));
        }
        let content = match kind {
            1 => {
                let v: serde_json::Value =
                    serde_json::from_slice(body).map_err(|_| bad("the text body is not JSON"))?;
                let arr = v
                    .as_array()
                    .ok_or_else(|| bad("the text body is not a list"))?;
                if arr.len() > MAX_ELEMENTS {
                    return Err(bad("too many elements"));
                }
                let mut els = Vec::with_capacity(arr.len());
                for e in arr {
                    let role = e
                        .get("role")
                        .and_then(|x| x.as_str())
                        .ok_or_else(|| bad("an element has no role"))?;
                    let value = e.get("value").and_then(|x| x.as_str()).unwrap_or("");
                    if role.len() > 64 || value.chars().count() > 4_000 {
                        return Err(bad("an element is too large"));
                    }
                    els.push(Element {
                        role: role.into(),
                        value: value.into(),
                    });
                }
                Content::Text(els)
            }
            2 => {
                if !body.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
                    return Err(bad("an image is a PNG"));
                }
                Content::Image(body.to_vec())
            }
            _ => return Err(bad("unknown frame kind")),
        };
        Ok(ScreenFrame {
            seq,
            t_ms,
            app,
            title,
            content,
        })
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], JarvisError> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.b.len())
            .ok_or_else(|| bad("the frame is shorter than it says"))?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
}

// ---- the filter ----

#[derive(Debug, Clone)]
pub struct Policy {
    pub denied: Vec<String>,
    pub images: bool,
}

fn matches_app(pattern: &str, app: &str) -> bool {
    let (p, a) = (pattern.to_lowercase(), app.to_lowercase());
    p.strip_suffix('*')
        .map_or(p == a, |prefix| a.starts_with(prefix))
}

const SENSITIVE_TITLE: &[&str] = &[
    "password",
    "passcode",
    "passphrase",
    "keychain",
    "credential",
    "one-time",
    "2fa",
    "recovery key",
];

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass {
        frame: ScreenFrame,
        hidden: usize,
        redacted: usize,
    },
    Drop(&'static str),
}

/// Decide what may be used of one frame. Dropped frames carry only a reason.
pub fn filter(mut f: ScreenFrame, p: &Policy, c: &Classifier) -> Verdict {
    if p.denied.iter().any(|d| matches_app(d, &f.app)) {
        return Verdict::Drop("application not allowed");
    }
    let title = f.title.to_lowercase();
    if SENSITIVE_TITLE.iter().any(|w| title.contains(w)) {
        return Verdict::Drop("sensitive window");
    }
    let (mut hidden, mut redacted) = (0, 0);
    match &mut f.content {
        Content::Image(_) => {
            if !p.images {
                return Verdict::Drop("images are off");
            }
        }
        Content::Text(els) => {
            for e in els.iter_mut() {
                if SECRET_ROLES.contains(&e.role.as_str()) {
                    if !e.value.is_empty() {
                        hidden += 1;
                    }
                    e.value.clear();
                    continue;
                }
                match c.classify(&e.value) {
                    Class::Restricted => {
                        e.value = "[withheld]".into();
                        hidden += 1;
                    }
                    Class::Confidential => {
                        let (v, n) = c.redact(&e.value);
                        e.value = v;
                        redacted += n.max(1);
                    }
                    _ => {}
                }
            }
        }
    }
    Verdict::Pass {
        frame: f,
        hidden,
        redacted,
    }
}

// ---- settings, consent ----

impl Core {
    pub fn screen_policy(&self) -> Policy {
        let denied = self
            .store()
            .read(|c| {
                c.prepare("SELECT pattern FROM screen_denied_apps ORDER BY pattern")?
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap_or_default();
        let images = self
            .store()
            .read(|c| {
                c.query_row("SELECT images FROM screen_settings WHERE id=1", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .is_ok_and(|v| v == 1);
        Policy { denied, images }
    }

    /// Owner action: whether images (not only text) may be taken, and the apps never captured.
    pub fn set_screen_settings(
        &self,
        images: Option<bool>,
        deny_add: Option<&str>,
        deny_remove: Option<&str>,
    ) -> Result<(), JarvisError> {
        for p in [deny_add, deny_remove].into_iter().flatten() {
            if p.is_empty()
                || p.len() > 128
                || !p
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-_*".contains(c))
            {
                return Err(bad(
                    "an application is a bundle identifier such as com.example.* ",
                ));
            }
        }
        self.store().write(|tx| {
            if let Some(i) = images {
                tx.execute(
                    "UPDATE screen_settings SET images=?1 WHERE id=1",
                    [i64::from(i)],
                )?;
            }
            if let Some(a) = deny_add {
                tx.execute(
                    "INSERT OR IGNORE INTO screen_denied_apps(pattern) VALUES (?1)",
                    [a],
                )?;
            }
            if let Some(a) = deny_remove {
                tx.execute("DELETE FROM screen_denied_apps WHERE pattern=?1", [a])?;
            }
            jarvis_store::events::publish_in(
                tx,
                "screen",
                "screen.settings",
                json!({"images": images}).to_string().as_bytes(),
            )?;
            Ok(())
        })
    }

    /// Owner action: allow one screen capture session of `target` ("display", "app:<bundle id>" or
    /// "window:<number>"). The ticket works once, for that target only, for one minute.
    pub fn screen_consent(&self, target: &str) -> Result<String, JarvisError> {
        check_target(target)?;
        let t = jarvis_contracts::new_uuid();
        let mut m = self
            .consents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = jarvis_contracts::now_unix_ms();
        m.retain(|_, (_, exp)| *exp > now);
        m.insert(t.clone(), (target.to_string(), now + CONSENT_TTL_MS));
        Ok(t)
    }

    fn take_screen_consent(&self, ticket: &str, target: &str) -> Result<(), JarvisError> {
        let mut m = self
            .consents
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = jarvis_contracts::now_unix_ms();
        match m.remove(ticket) {
            Some((t, exp)) if t == target && exp > now => Ok(()),
            _ => Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "this screen capture was not allowed for this session",
            )),
        }
    }
}

pub fn check_target(t: &str) -> Result<(), JarvisError> {
    let ok = t == "display"
        || t.strip_prefix("app:").is_some_and(|a| {
            !a.is_empty()
                && a.len() <= 128
                && a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-_".contains(c))
        })
        || t.strip_prefix("window:").is_some_and(|w| {
            !w.is_empty() && w.len() <= 10 && w.chars().all(|c| c.is_ascii_digit())
        });
    if ok {
        Ok(())
    } else {
        Err(bad(
            "a target is display, app:<bundle id> or window:<number>",
        ))
    }
}

// ---- the session ----

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Stats {
    pub frames_in: u64,
    pub delivered: u64,
    pub dropped_policy: u64,
    pub rejected: u64,
    pub overflow: u64,
    pub hidden: u64,
    pub redacted: u64,
}

struct Ring {
    frames: VecDeque<ScreenFrame>,
    stats: Stats,
    next_seq: u64,
}

struct Shared {
    ring: Mutex<Ring>,
    cancel: AtomicBool,
}

struct Guarded {
    inner: Box<dyn CaptureSource + Send>,
    shared: Arc<Shared>,
    started: Instant,
    deadline: Duration,
}

impl CaptureSource for Guarded {
    fn open(&mut self) -> Result<(), JarvisError> {
        self.started = Instant::now();
        self.inner.open()
    }
    fn poll(&mut self, wait: Duration) -> Poll {
        if self.shared.cancel.load(Ordering::SeqCst) || self.started.elapsed() >= self.deadline {
            return Poll::End;
        }
        self.inner.poll(wait)
    }
    fn close(&mut self) {
        self.inner.close();
    }
}

pub struct ScreenSession {
    shared: Arc<Shared>,
    handle: Option<std::thread::JoinHandle<Result<String, JarvisError>>>,
}

impl ScreenSession {
    /// Start a capture of `target` with the owner's `consent` ticket. Refused (and the source never
    /// opened) without a live permission for the screen or without a valid consent for this target.
    pub fn start(
        core: &Arc<Core>,
        source: Box<dyn CaptureSource + Send>,
        target: &str,
        consent: &str,
        deadline_ms: u64,
    ) -> Result<Self, JarvisError> {
        check_target(target)?;
        if deadline_ms == 0 || deadline_ms > 10 * 60_000 {
            return Err(bad("a session lasts 1 ms to 10 minutes"));
        }
        if core.permission_state("screen", "*")? != "GRANTED" {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "the owner has not allowed screen capture",
            ));
        }
        core.take_screen_consent(consent, target)?;
        let shared = Arc::new(Shared {
            ring: Mutex::new(Ring {
                frames: VecDeque::new(),
                stats: Stats::default(),
                next_seq: 0,
            }),
            cancel: AtomicBool::new(false),
        });
        let (core2, sh) = (core.clone(), shared.clone());
        let handle = std::thread::spawn(move || {
            let mut g = Guarded {
                inner: source,
                shared: sh.clone(),
                started: Instant::now(),
                deadline: Duration::from_millis(deadline_ms),
            };
            let policy = core2.screen_policy();
            let res = core2.run_capture("screen", "*", &mut g, &mut |bytes| {
                let mut r = sh
                    .ring
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let frame = match ScreenFrame::decode(bytes) {
                    Ok(f) if f.seq >= r.next_seq => f,
                    _ => {
                        r.stats.rejected += 1;
                        return true;
                    }
                };
                r.next_seq = frame.seq + 1;
                r.stats.frames_in += 1;
                match filter(frame, &policy, core2.classifier()) {
                    Verdict::Drop(why) => {
                        r.stats.dropped_policy += 1;
                        drop(r);
                        core2.screen_note("screen.frame_dropped", why);
                    }
                    Verdict::Pass {
                        frame,
                        hidden,
                        redacted,
                    } => {
                        r.stats.hidden += hidden as u64;
                        r.stats.redacted += redacted as u64;
                        r.stats.delivered += 1;
                        if r.frames.len() >= MAX_RING {
                            r.frames.pop_front();
                            r.stats.overflow += 1;
                        }
                        r.frames.push_back(frame);
                    }
                }
                true
            });
            // Whatever the ending, nothing captured is kept unless the consumer already took it.
            if !matches!(&res, Ok(r) if r.reason == "source ended")
                || sh.cancel.load(Ordering::SeqCst)
            {
                sh.ring
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .frames
                    .clear();
            }
            res.map(|r| r.reason)
        });
        Ok(ScreenSession {
            shared,
            handle: Some(handle),
        })
    }

    pub fn read(&self, max: usize) -> Vec<ScreenFrame> {
        let mut r = self
            .shared
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let n = max.min(r.frames.len());
        r.frames.drain(..n).collect()
    }

    pub fn stats(&self) -> Stats {
        self.shared
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stats
            .clone()
    }

    pub fn finished(&self) -> bool {
        self.handle
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
    }

    /// Stop now, drop what was not read, and wait until the source is closed.
    pub fn cancel(mut self) -> Result<String, JarvisError> {
        self.shared.cancel.store(true, Ordering::SeqCst);
        self.join()
    }

    pub fn wait(mut self) -> Result<String, JarvisError> {
        self.join()
    }

    fn join(&mut self) -> Result<String, JarvisError> {
        match self.handle.take() {
            Some(h) => h
                .join()
                .unwrap_or_else(|_| Err(bad("the screen session failed"))),
            None => Err(bad("the session already ended")),
        }
    }
}

impl Drop for ScreenSession {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        self.shared
            .ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .frames
            .clear();
    }
}

impl Core {
    fn screen_note(&self, kind: &str, reason: &str) {
        let _ = self.store().write(|tx| {
            jarvis_store::events::publish_in(
                tx,
                "screen",
                kind,
                json!({"reason": reason}).to_string().as_bytes(),
            )?;
            Ok(())
        });
    }
}

// ---- the helper process as a source ----

/// Runs a helper that writes frames to its standard output, each as a 4-byte little-endian length and
/// then the frame. The helper is stopped when the capture ends, however it ends.
pub struct HelperSource {
    program: std::path::PathBuf,
    args: Vec<String>,
    child: Option<Child>,
    rx: Option<Receiver<Vec<u8>>>,
    reader: Option<std::thread::JoinHandle<()>>,
}

impl HelperSource {
    pub fn new(program: &std::path::Path, args: &[&str]) -> Self {
        HelperSource {
            program: program.into(),
            args: args.iter().map(|a| (*a).to_string()).collect(),
            child: None,
            rx: None,
            reader: None,
        }
    }
}

impl CaptureSource for HelperSource {
    fn open(&mut self) -> Result<(), JarvisError> {
        let mut child = Command::new(&self.program)
            .args(&self.args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| {
                JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    "the screen helper could not start",
                )
            })?;
        let mut out = child
            .stdout
            .take()
            .ok_or_else(|| bad("no output from the helper"))?;
        let (tx, rx) = channel();
        self.reader = Some(std::thread::spawn(move || loop {
            let mut len = [0u8; 4];
            if out.read_exact(&mut len).is_err() {
                return;
            }
            let n = u32::from_le_bytes(len) as usize;
            if n == 0 || n > MAX_IMAGE + 2_048 {
                return; // a length no frame can have: stop reading
            }
            let mut buf = vec![0u8; n];
            if out.read_exact(&mut buf).is_err() || tx.send(buf).is_err() {
                return;
            }
        }));
        self.child = Some(child);
        self.rx = Some(rx);
        Ok(())
    }

    fn poll(&mut self, wait: Duration) -> Poll {
        match self.rx.as_ref().map(|r| r.recv_timeout(wait)) {
            Some(Ok(f)) => Poll::Frame(f),
            Some(Err(RecvTimeoutError::Timeout)) => Poll::Idle,
            _ => Poll::End,
        }
    }

    fn close(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.rx = None;
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

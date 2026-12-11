//! Gmail and Google Calendar, read only (M10, owner-approved design of 2026-12-05).
//!
//! The owner makes an OAuth client of type "desktop app" in their own Google project and saves its
//! id and secret under Connections. Signing in uses PKCE and a one-shot listener on 127.0.0.1 that
//! lives at most five minutes, takes one valid request and is then closed. Only the two read-only
//! scopes are ever asked for. The long-lived token goes to the Keychain slot of that service and
//! nowhere else; it is never returned, logged or put in an error. What Google returns is data:
//! few fields, cleaned, never stored and never given to an agent. Mail bodies are never requested.
//! Only the fixed hosts below are contacted, through the allow-listed HTTPS transport.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_gateway::transport::{HttpRequest, Transport, TransportError};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The only hosts the connector may be given.
pub const HOSTS: [&str; 4] = [
    "accounts.google.com",
    "oauth2.googleapis.com",
    "gmail.googleapis.com",
    "www.googleapis.com",
];
const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const CLIENT_ID_SLOT: &str = "connector:google-client-id";
const CLIENT_SECRET_SLOT: &str = "connector:google-client-secret";
const SIGN_IN_MS: u64 = 300_000;
const MIN_GAP: Duration = Duration::from_secs(2);
const TIMEOUT_MS: u64 = 10_000;
const MAX_ITEMS: usize = 10;

/// One service: the name the owner sees, the Keychain slot of its token and its only scope.
pub(crate) struct Service {
    pub name: &'static str,
    pub slot: &'static str,
    pub scope: &'static str,
}

pub(crate) const SERVICES: [Service; 4] = [
    Service {
        name: "gmail",
        slot: "connector:gmail",
        scope: "https://www.googleapis.com/auth/gmail.readonly",
    },
    Service {
        name: "calendar",
        slot: "connector:google-calendar",
        scope: "https://www.googleapis.com/auth/calendar.readonly",
    },
    // The two write services exist only for the approved actions of ADR-043: one event, one draft. The owner
    // connects each on purpose, apart from the read ones, and the core calls nothing but those two endpoints.
    Service {
        name: "calendar_write",
        slot: "connector:google-calendar-write",
        scope: "https://www.googleapis.com/auth/calendar.events",
    },
    Service {
        name: "mail_compose",
        slot: "connector:gmail-compose",
        scope: "https://www.googleapis.com/auth/gmail.compose",
    },
];

/// Opens the sign-in page in the owner's browser. The window never receives the address.
pub trait Opener: Send + Sync {
    fn open(&self, url: &str) -> bool;
}

/// macOS `open`, and only for an address on Google's sign-in host.
pub struct SystemOpener;

impl Opener for SystemOpener {
    fn open(&self, url: &str) -> bool {
        url.starts_with("https://accounts.google.com/")
            && std::process::Command::new("/usr/bin/open")
                .arg(url)
                .status()
                .is_ok_and(|s| s.success())
    }
}

pub(crate) struct Google {
    transport: Arc<dyn Transport>,
    opener: Arc<dyn Opener>,
    last: Mutex<Option<Instant>>,
    /// Per service: "waiting", or the outcome of the last sign-in in words. Never a token.
    state: Arc<Mutex<HashMap<&'static str, String>>>,
}

fn fail(code: ErrorCode, m: &str) -> JarvisError {
    JarvisError::new(code, m)
}

fn invalid(m: &str) -> JarvisError {
    fail(ErrorCode::InvalidArgument, m)
}

fn clean(v: &Value, max: usize) -> String {
    v.as_str()
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect()
}

fn b64url(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..=c.len() {
            out.push(char::from(T[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

/// Percent-encode everything but unreserved characters.
fn enc(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            o.push(char::from(b));
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn dec(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(h, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// A random verifier of 64 hex characters and its S256 challenge.
fn pkce() -> (String, String) {
    let v = format!(
        "{}{}",
        jarvis_contracts::new_uuid().replace('-', ""),
        jarvis_contracts::new_uuid().replace('-', "")
    );
    let c = b64url(&Sha256::digest(v.as_bytes()));
    (v, c)
}

/// The sign-in address for one service. Only its read-only scope is requested.
fn auth_url(client_id: &str, redirect: &str, scope: &str, state: &str, challenge: &str) -> String {
    format!(
        "{AUTH_URL}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256&access_type=offline&prompt=consent",
        enc(client_id),
        enc(redirect),
        enc(scope),
        enc(state),
        enc(challenge)
    )
}

/// What the one request to the local listener said.
#[derive(Debug, PartialEq, Eq)]
enum Callback {
    Code(String),
    Denied,
    Wrong,
    /// Not the callback at all (for instance a browser asking for an icon): keep waiting.
    Other,
}

fn parse_callback(head: &str, state: &str) -> Callback {
    let Some(line) = head.lines().next() else {
        return Callback::Other;
    };
    let mut parts = line.split(' ');
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let Some(query) = target.strip_prefix("/callback?") else {
        return Callback::Other;
    };
    if method != "GET" {
        return Callback::Wrong;
    }
    let get = |k: &str| {
        query
            .split('&')
            .find_map(|p| p.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
            .and_then(dec)
    };
    if get("state").as_deref() != Some(state) {
        return Callback::Wrong;
    }
    if get("error").is_some() {
        return Callback::Denied;
    }
    match get("code") {
        Some(c) if !c.is_empty() && c.len() <= 2048 => Callback::Code(c),
        _ => Callback::Wrong,
    }
}

/// Read the request head up to the blank line (at most 4096 bytes, at most the stream's read timeout). One
/// `read` can return only the first part of a request on a busy machine, which made a valid callback look
/// wrong.
fn read_request_head(s: &mut impl Read) -> String {
    let mut buf = [0u8; 4096];
    let mut n = 0;
    while n < buf.len() {
        match s.read(&mut buf[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => {
                n += k;
                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
        }
    }
    String::from_utf8_lossy(&buf[..n]).into_owned()
}

/// Wait for one valid callback, at most `SIGN_IN_MS`, then close the listener.
fn wait_for_callback(listener: &TcpListener, state: &str) -> Result<String, &'static str> {
    listener
        .set_nonblocking(true)
        .map_err(|_| "the sign-in listener could not start")?;
    let deadline = Instant::now() + Duration::from_millis(SIGN_IN_MS);
    while Instant::now() < deadline {
        let Ok((mut s, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        };
        let _ = s.set_nonblocking(false);
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let head = read_request_head(&mut s);
        let (got, page) = match parse_callback(&head, state) {
            Callback::Code(c) => (
                Some(Ok(c)),
                "Signed in. You can close this tab and go back to JARVIS.",
            ),
            Callback::Denied => (
                Some(Err("sign-in was cancelled")),
                "Cancelled. You can close this tab.",
            ),
            Callback::Wrong => (
                Some(Err("the sign-in answer was not valid")),
                "Not valid. You can close this tab.",
            ),
            Callback::Other => (None, "Not found."),
        };
        let status = if got.as_ref().is_some_and(Result::is_ok) {
            "200 OK"
        } else {
            "400 Bad Request"
        };
        let body = format!("<!doctype html><meta charset=utf-8><title>JARVIS</title><p>{page}</p>");
        let _ = write!(
            s,
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
            body.len()
        );
        if let Some(r) = got {
            return r;
        }
    }
    Err("sign-in timed out")
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{k}={}", enc(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Civil date from days since 1970-01-01 (proleptic Gregorian).
fn rfc3339(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

fn send(
    t: &dyn Transport,
    method: &'static str,
    url: String,
    headers: Vec<(String, String)>,
    body: String,
) -> Result<Value, JarvisError> {
    let resp = t
        .send(&HttpRequest {
            method,
            url,
            headers,
            body,
            timeout_ms: TIMEOUT_MS,
        })
        .map_err(|e| match e {
            TransportError::Timeout => {
                fail(ErrorCode::DeadlineExceeded, "Google did not answer in time")
            }
            TransportError::Connect => fail(
                ErrorCode::CapabilityUnavailable,
                "Google could not be reached",
            ),
        })?;
    match resp.status {
        200 => serde_json::from_str(&resp.body).map_err(|_| {
            fail(
                ErrorCode::CapabilityUnavailable,
                "Google sent an answer that could not be read",
            )
        }),
        400 | 401 | 403 => Err(fail(
            ErrorCode::PermissionDenied,
            "Google did not accept the request: sign in again under Connections",
        )),
        429 => Err(fail(
            ErrorCode::ResourceExhausted,
            "Google asked to slow down",
        )),
        _ => Err(fail(
            ErrorCode::CapabilityUnavailable,
            "Google answered with an unexpected status",
        )),
    }
}

impl Core {
    /// Allow Google calls through `transport` (limited to [`HOSTS`]); `opener` shows the sign-in page.
    pub fn attach_google(&self, transport: Arc<dyn Transport>, opener: Arc<dyn Opener>) {
        *self
            .google
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(Google {
            transport,
            opener,
            last: Mutex::new(None),
            state: Arc::new(Mutex::new(HashMap::new())),
        }));
    }

    fn google(&self) -> Result<Arc<Google>, JarvisError> {
        self.google
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                fail(
                    ErrorCode::CapabilityUnavailable,
                    "Google access is not attached",
                )
            })
    }

    fn secret(&self, slot: &str) -> Option<String> {
        self.credential_store()
            .ok()
            .and_then(|k| k.get(slot).ok())
            .and_then(|b| String::from_utf8(b).ok())
            .filter(|t| !t.trim().is_empty())
    }

    fn service(name: &str) -> Result<&'static Service, JarvisError> {
        SERVICES
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| invalid("unknown Google service"))
    }

    fn client(&self) -> Result<(String, String), JarvisError> {
        match (self.secret(CLIENT_ID_SLOT), self.secret(CLIENT_SECRET_SLOT)) {
            (Some(i), Some(s)) => Ok((i, s)),
            _ => Err(fail(
                ErrorCode::CapabilityUnavailable,
                "save the Google client id and secret under Connections first",
            )),
        }
    }

    /// What is set up, in words and booleans only.
    pub fn google_view(&self) -> Result<Value, JarvisError> {
        let attached = self.google().ok();
        let services: Vec<Value> = SERVICES
            .iter()
            .map(|s| {
                let state = attached
                    .as_ref()
                    .and_then(|g| g.state.lock().ok().and_then(|m| m.get(s.name).cloned()));
                json!({"service": s.name, "connected": self.secret(s.slot).is_some(), "state": state})
            })
            .collect();
        Ok(json!({"attached": attached.is_some(),
            "client": self.secret(CLIENT_ID_SLOT).is_some() && self.secret(CLIENT_SECRET_SLOT).is_some(),
            "services": services}))
    }

    /// Start a sign-in for one service. The browser opens on Google's page; the answer comes back
    /// to a listener that accepts one valid request within five minutes.
    pub fn google_begin(&self, service: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        let svc = Self::service(service)?;
        let g = self.google()?;
        let (client_id, client_secret) = self.client()?;
        {
            let mut st = g
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if st.values().any(|v| v == "waiting") {
                return Err(fail(
                    ErrorCode::ResourceExhausted,
                    "a sign-in is already waiting for you",
                ));
            }
            st.insert(svc.name, "waiting".into());
        }
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|_| {
            g.state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(svc.name);
            fail(
                ErrorCode::CapabilityUnavailable,
                "the sign-in listener could not start",
            )
        })?;
        let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
        let redirect = format!("http://127.0.0.1:{port}/callback");
        let state = jarvis_contracts::new_uuid();
        let (verifier, challenge) = pkce();
        let url = auth_url(&client_id, &redirect, svc.scope, &state, &challenge);
        if !g.opener.open(&url) {
            g.state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(svc.name);
            return Err(fail(
                ErrorCode::CapabilityUnavailable,
                "the browser could not be opened",
            ));
        }
        let keys = self.credential_store()?;
        let (transport, states) = (g.transport.clone(), g.state.clone());
        let name = svc.name;
        let slot = svc.slot;
        std::thread::spawn(move || {
            let outcome: Result<(), String> = (|| {
                let code = wait_for_callback(&listener, &state).map_err(str::to_string)?;
                drop(listener);
                let body = form(&[
                    ("code", &code),
                    ("client_id", &client_id),
                    ("client_secret", &client_secret),
                    ("redirect_uri", &redirect),
                    ("grant_type", "authorization_code"),
                    ("code_verifier", &verifier),
                ]);
                let v = send(
                    transport.as_ref(),
                    "POST",
                    TOKEN_URL.into(),
                    vec![(
                        "Content-Type".into(),
                        "application/x-www-form-urlencoded".into(),
                    )],
                    body,
                )
                .map_err(|e| e.message)?;
                let refresh = v["refresh_token"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .ok_or("Google gave no lasting access: try again")?;
                keys.put(slot, refresh.as_bytes())
                    .map_err(|_| "the token could not be saved".to_string())
            })();
            let words = match outcome {
                Ok(()) => "connected".to_string(),
                Err(e) => e,
            };
            states
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(name, words);
        });
        Ok(json!({"service": svc.name, "waiting": true}))
    }

    /// Forget one service: its token is removed from the Keychain.
    pub fn google_disconnect(&self, service: &str) -> Result<Value, JarvisError> {
        let svc = Self::service(service)?;
        self.credential_store()?.delete(svc.slot)?;
        if let Ok(g) = self.google() {
            g.state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(svc.name);
        }
        Ok(json!({"service": svc.name, "connected": false}))
    }

    /// A short-lived access token from the saved long-lived one, also limited to one use per two seconds.
    fn google_access(&self, svc: &Service) -> Result<(Arc<Google>, String), JarvisError> {
        self.admit()?;
        let g = self.google()?;
        let refresh = self.secret(svc.slot).ok_or_else(|| {
            fail(
                ErrorCode::CapabilityUnavailable,
                "this service is not connected: sign in under Connections",
            )
        })?;
        let (client_id, client_secret) = self.client()?;
        {
            let mut last = g
                .last
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if last.is_some_and(|t| t.elapsed() < MIN_GAP) {
                return Err(fail(
                    ErrorCode::ResourceExhausted,
                    "wait a moment before asking Google again",
                ));
            }
            *last = Some(Instant::now());
        }
        let body = form(&[
            ("client_id", &client_id),
            ("client_secret", &client_secret),
            ("refresh_token", &refresh),
            ("grant_type", "refresh_token"),
        ]);
        let v = send(
            g.transport.as_ref(),
            "POST",
            TOKEN_URL.into(),
            vec![(
                "Content-Type".into(),
                "application/x-www-form-urlencoded".into(),
            )],
            body,
        )?;
        let token = v["access_token"]
            .as_str()
            .filter(|t| !t.is_empty())
            .ok_or_else(|| {
                fail(
                    ErrorCode::PermissionDenied,
                    "Google gave no access: sign in again under Connections",
                )
            })?
            .to_string();
        Ok((g, token))
    }

    fn google_get(g: &Google, token: &str, url: String) -> Result<Value, JarvisError> {
        send(
            g.transport.as_ref(),
            "GET",
            url,
            vec![("Authorization".into(), format!("Bearer {token}"))],
            String::new(),
        )
    }

    /// Unread count and sender and subject of the newest inbox messages. Bodies are never requested.
    pub fn google_gmail(&self) -> Result<Value, JarvisError> {
        let (g, token) = self.google_access(Self::service("gmail")?)?;
        let base = "https://gmail.googleapis.com/gmail/v1/users/me";
        let label = Self::google_get(&g, &token, format!("{base}/labels/INBOX"))?;
        let list = Self::google_get(
            &g,
            &token,
            format!("{base}/messages?maxResults={MAX_ITEMS}&labelIds=INBOX"),
        )?;
        let mut messages = Vec::new();
        for m in list["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_ITEMS)
        {
            let Some(id) = m["id"]
                .as_str()
                .filter(|i| i.chars().all(|c| c.is_ascii_alphanumeric()))
            else {
                continue;
            };
            let v = Self::google_get(
                &g,
                &token,
                format!("{base}/messages/{id}?format=metadata&metadataHeaders=From&metadataHeaders=Subject"),
            )?;
            let header = |n: &str| {
                v["payload"]["headers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|h| {
                        h["name"]
                            .as_str()
                            .is_some_and(|x| x.eq_ignore_ascii_case(n))
                    })
                    .map_or_else(String::new, |h| clean(&h["value"], 200))
            };
            messages.push(json!({"from": header("From"), "subject": header("Subject")}));
        }
        Ok(
            json!({"unread": label["messagesUnread"].as_u64().unwrap_or(0), "messages": messages, "untrusted": true}),
        )
    }

    /// The next events of the main calendar: title and start only.
    pub fn google_calendar(&self) -> Result<Value, JarvisError> {
        let (g, token) = self.google_access(Self::service("calendar")?)?;
        let from = enc(&rfc3339(jarvis_contracts::now_unix_ms()));
        let v = Self::google_get(
            &g,
            &token,
            format!("https://www.googleapis.com/calendar/v3/calendars/primary/events?maxResults={MAX_ITEMS}&singleEvents=true&orderBy=startTime&timeMin={from}"),
        )?;
        let events: Vec<Value> = v["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(MAX_ITEMS)
            .map(|e| {
                let start = if e["start"]["dateTime"].is_string() {
                    &e["start"]["dateTime"]
                } else {
                    &e["start"]["date"]
                };
                json!({"title": clean(&e["summary"], 200), "start": clean(start, 40)})
            })
            .collect();
        Ok(json!({"events": events, "untrusted": true}))
    }

    fn google_post(
        g: &Google,
        token: &str,
        url: String,
        body: String,
    ) -> Result<Value, JarvisError> {
        send(
            g.transport.as_ref(),
            "POST",
            url,
            vec![
                ("Authorization".into(), format!("Bearer {token}")),
                ("Content-Type".into(), "application/json".into()),
            ],
            body,
        )
    }

    /// Add one event to the main calendar (an approved action, ADR-043). The times are UTC milliseconds.
    pub(crate) fn google_calendar_create(
        &self,
        title: &str,
        start_ms: i64,
        end_ms: i64,
    ) -> Result<(), JarvisError> {
        let (g, token) = self.google_access(Self::service("calendar_write")?)?;
        let body = json!({
            "summary": title,
            "start": {"dateTime": rfc3339(start_ms), "timeZone": "UTC"},
            "end": {"dateTime": rfc3339(end_ms), "timeZone": "UTC"},
        })
        .to_string();
        Self::google_post(
            &g,
            &token,
            "https://www.googleapis.com/calendar/v3/calendars/primary/events".into(),
            body,
        )
        .map(|_| ())
    }

    /// Save one draft (an approved action, ADR-043). It is never sent: the core calls the drafts endpoint only,
    /// and the owner sends from Gmail themselves.
    pub(crate) fn google_mail_draft(
        &self,
        to: &str,
        subject: &str,
        text: &str,
    ) -> Result<(), JarvisError> {
        let (g, token) = self.google_access(Self::service("mail_compose")?)?;
        let subject = if subject.is_ascii() {
            subject.to_string()
        } else {
            format!("=?UTF-8?B?{}?=", b64std(subject.as_bytes()))
        };
        let mime = format!(
            "To: {to}\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n{}",
            b64std(text.as_bytes())
        );
        let body = json!({"message": {"raw": b64url(mime.as_bytes())}}).to_string();
        Self::google_post(
            &g,
            &token,
            "https://gmail.googleapis.com/gmail/v1/users/me/drafts".into(),
            body,
        )
        .map(|_| ())
    }

    /// Search the owner's mail: sender, subject, date and a snippet of the newest matches. Untrusted.
    pub fn google_mail_search(&self, query: &str) -> Result<Value, JarvisError> {
        let (g, token) = self.google_access(Self::service("gmail")?)?;
        let base = "https://gmail.googleapis.com/gmail/v1/users/me";
        let list = Self::google_get(
            &g,
            &token,
            format!("{base}/messages?maxResults=5&q={}", enc(query)),
        )?;
        let mut messages = Vec::new();
        for m in list["messages"].as_array().into_iter().flatten().take(5) {
            let Some(id) = m["id"]
                .as_str()
                .filter(|i| !i.is_empty() && i.chars().all(|c| c.is_ascii_alphanumeric()))
            else {
                continue;
            };
            let v = Self::google_get(
                &g,
                &token,
                format!("{base}/messages/{id}?format=metadata&metadataHeaders=From&metadataHeaders=Subject&metadataHeaders=Date"),
            )?;
            let header = |n: &str| {
                v["payload"]["headers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|h| {
                        h["name"]
                            .as_str()
                            .is_some_and(|x| x.eq_ignore_ascii_case(n))
                    })
                    .map_or_else(String::new, |h| clean(&h["value"], 200))
            };
            messages.push(
                json!({"id": id, "from": header("From"), "subject": header("Subject"),
                "date": header("Date"), "snippet": clean(&v["snippet"], 200)}),
            );
        }
        Ok(json!({"messages": messages, "untrusted": true}))
    }

    /// Read one message's plain text (at most 4000 characters). Untrusted: it can say anything.
    pub fn google_mail_read(&self, id: &str) -> Result<Value, JarvisError> {
        if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(invalid("that is not a message id from mail.search"));
        }
        let (g, token) = self.google_access(Self::service("gmail")?)?;
        let v = Self::google_get(
            &g,
            &token,
            format!("https://gmail.googleapis.com/gmail/v1/users/me/messages/{id}?format=full"),
        )?;
        let header = |n: &str| {
            v["payload"]["headers"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|h| {
                    h["name"]
                        .as_str()
                        .is_some_and(|x| x.eq_ignore_ascii_case(n))
                })
                .map_or_else(String::new, |h| clean(&h["value"], 200))
        };
        let text = plain_text(&v["payload"], 0).unwrap_or_default();
        let text: String = text
            .chars()
            .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
            .take(4000)
            .collect();
        Ok(
            json!({"from": header("From"), "subject": header("Subject"), "date": header("Date"),
            "text": text, "untrusted": true}),
        )
    }
}

/// The first text/plain part of a message, decoded (depth-limited).
fn plain_text(part: &Value, depth: u32) -> Option<String> {
    if depth > 6 {
        return None;
    }
    if part["mimeType"] == "text/plain" {
        if let Some(d) = part["body"]["data"].as_str() {
            return String::from_utf8(b64url_decode(d)?).ok();
        }
    }
    part["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .find_map(|p| plain_text(p, depth + 1))
}

fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// Standard base64 with padding (RFC 2045 body and RFC 2047 subjects).
fn b64std(b: &[u8]) -> String {
    let mut s: String = b64url(b)
        .chars()
        .map(|c| match c {
            '-' => '+',
            '_' => '/',
            c => c,
        })
        .collect();
    while s.len() & 3 != 0 {
        s.push('=');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenge_matches_the_rfc7636_example() {
        // RFC 7636 appendix B.
        let c = b64url(&Sha256::digest(
            b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk",
        ));
        assert_eq!(c, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (v, ch) = pkce();
        assert_eq!(v.len(), 64);
        assert_eq!(ch.len(), 43);
    }

    #[test]
    fn encoding_round_trips_and_dates_are_right() {
        assert_eq!(enc("a b/c"), "a%20b%2Fc");
        assert_eq!(dec("a%20b%2Fc+d").as_deref(), Some("a b/c d"));
        assert!(dec("%zz").is_none());
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(1_700_000_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(rfc3339(951_782_400_000), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn only_a_valid_callback_with_the_right_state_gives_a_code() {
        let ok = "GET /callback?code=4%2F0abc&state=s1 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(parse_callback(ok, "s1"), Callback::Code("4/0abc".into()));
        assert_eq!(parse_callback(ok, "other"), Callback::Wrong);
        assert_eq!(
            parse_callback("GET /callback?code=x HTTP/1.1", "s1"),
            Callback::Wrong
        );
        assert_eq!(
            parse_callback("POST /callback?code=x&state=s1 HTTP/1.1", "s1"),
            Callback::Wrong
        );
        assert_eq!(
            parse_callback("GET /callback?error=access_denied&state=s1 HTTP/1.1", "s1"),
            Callback::Denied
        );
        assert_eq!(
            parse_callback("GET /favicon.ico HTTP/1.1", "s1"),
            Callback::Other
        );
        assert_eq!(
            parse_callback("GET /callback?code=&state=s1 HTTP/1.1", "s1"),
            Callback::Wrong
        );
    }

    #[test]
    fn base64_helpers_round_trip_and_pad() {
        use super::{b64std, b64url, b64url_decode, plain_text};
        assert_eq!(b64std(b"Ma"), "TWE=");
        assert_eq!(b64std("è".as_bytes()), "w6g=");
        assert_eq!(
            b64url_decode(&b64url(b"any carnal pleas")).unwrap(),
            b"any carnal pleas"
        );
        assert_eq!(b64url_decode("SGVsbG8gdGhlcmU").unwrap(), b"Hello there");
        assert!(b64url_decode("a$b").is_none());
        let deep = (0..10).fold(
            serde_json::json!({"mimeType": "text/plain", "body": {"data": "SGk"}}),
            |inner, _| serde_json::json!({"parts": [inner]}),
        );
        assert!(plain_text(&deep, 0).is_none(), "depth is limited");
    }

    #[test]
    fn the_sign_in_address_asks_for_one_scope_and_only_the_two_approved_writes_are_not_read_only() {
        let writes: Vec<&str> = SERVICES
            .iter()
            .filter(|s| !s.scope.ends_with(".readonly"))
            .map(|s| s.name)
            .collect();
        assert_eq!(writes, ["calendar_write", "mail_compose"]);
        for s in &SERVICES {
            let u = auth_url("id", "http://127.0.0.1:1/callback", s.scope, "st", "ch");
            assert!(u.starts_with("https://accounts.google.com/"));
            assert!(u.contains("code_challenge_method=S256"));
            assert_eq!(u.matches("scope=").count(), 1);
        }
    }
}

#[cfg(test)]
mod head_tests {
    use super::read_request_head;
    use std::io::Read;

    /// Hands out its bytes a few at a time, like a slow connection.
    struct Trickle(Vec<u8>);
    impl Read for Trickle {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let k = self.0.len().min(out.len()).min(7);
            out[..k].copy_from_slice(&self.0[..k]);
            self.0.drain(..k);
            Ok(k)
        }
    }

    #[test]
    fn a_request_that_arrives_in_pieces_is_read_whole() {
        let req = "GET /?code=abc&state=xyz HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\nignored";
        let head = read_request_head(&mut Trickle(req.as_bytes().to_vec()));
        assert!(head.starts_with("GET /?code=abc&state=xyz HTTP/1.1"));
        assert!(head.contains("\r\n\r\n"));
    }
}

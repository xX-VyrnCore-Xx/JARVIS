//! Capture permissions and the gate in front of every capture source (REQ-PRIVACY-002, the core side
//! of REQ-AMBIENT-ASSISTANT-002). Nothing here records anything: it decides whether a source may be
//! opened, keeps every open capture visible, stops it the moment the owner revokes, and lets the
//! owner export, delete and age out what is stored. Real microphone and screen sources arrive in
//! later slices behind [`CaptureSource`]; the gate is the same for all of them.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A project's name, conversations (id, title) and artifacts (id, name, media type, object).
type ProjectRows = (
    String,
    Vec<(String, String)>,
    Vec<(String, String, String, String)>,
);

pub const KINDS: &[&str] = &["microphone", "screen", "accessibility", "folder"];
/// A grant without an end is allowed, but a time-limited one cannot exceed 30 days.
pub const MAX_TTL_MS: i64 = 30 * 24 * 3_600_000;
pub const DELETE_PHRASE: &str = "DELETE MY DATA";
/// Data classes the owner can set a retention for, with how each is aged out. More are added by the
/// slices that start storing audio and screen content.
const CLASSES: &[&str] = &["capture_history", "messages", "audio_raw"];

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

/// A live capture the core can stop from outside.
pub(crate) struct Live {
    kind: String,
    scope: String,
    stop: Arc<AtomicBool>,
    reason: Arc<Mutex<String>>,
}

pub(crate) type LiveMap = Mutex<HashMap<String, Live>>;

/// One poll of a capture source. A source must return within a bounded time so a stop is seen.
pub enum Poll {
    Frame(Vec<u8>),
    Idle,
    End,
}

/// Anything that captures (microphone, screen, files): opened only through the gate.
pub trait CaptureSource {
    fn open(&mut self) -> Result<(), JarvisError>;
    fn poll(&mut self, wait: Duration) -> Poll;
    /// Always called once `open` was, on every exit path.
    fn close(&mut self);
}

#[derive(Debug, PartialEq, Eq)]
pub struct CaptureReport {
    pub frames: u64,
    pub reason: String,
}

/// Permission scope rules: the device kinds have one scope, `*`; a folder is an absolute path
/// without `..` or control characters.
fn check_scope(kind: &str, scope: &str) -> Result<(), JarvisError> {
    if !KINDS.contains(&kind) {
        return Err(bad("kind is microphone, screen, accessibility or folder"));
    }
    if kind != "folder" {
        return if scope == "*" {
            Ok(())
        } else {
            Err(bad("this permission has one scope, `*`"))
        };
    }
    if !scope.starts_with('/')
        || scope.len() > 1024
        || scope.chars().any(char::is_control)
        || scope.split('/').any(|p| p == ".." || p == ".")
    {
        return Err(bad(
            "a folder is an absolute path without `.`, `..` or control characters",
        ));
    }
    Ok(())
}

fn folder_covers(granted: &str, wanted: &str) -> bool {
    let g = granted.trim_end_matches('/');
    wanted == granted || wanted == g || wanted.starts_with(&format!("{g}/"))
}

impl Core {
    fn live(&self) -> std::sync::MutexGuard<'_, HashMap<String, Live>> {
        self.captures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Owner action: `grant` (optionally for `ttl_ms`), `deny` or `revoke`. Deny and revoke stop every
    /// live capture of that permission before returning.
    pub fn set_permission(
        &self,
        kind: &str,
        scope: &str,
        action: &str,
        ttl_ms: Option<i64>,
    ) -> Result<(), JarvisError> {
        check_scope(kind, scope)?;
        if self.is_restricted(scope) {
            return Err(bad("the scope appears to contain secret material"));
        }
        let (state, expires) = match action {
            "grant" => {
                let ttl = ttl_ms.map(|t| t.clamp(1, MAX_TTL_MS));
                (
                    "GRANTED",
                    ttl.map(|t| jarvis_contracts::now_unix_ms().saturating_add(t)),
                )
            }
            "deny" => ("DENIED", None),
            "revoke" => ("REVOKED", None),
            _ => return Err(bad("action is grant, deny or revoke")),
        };
        let now = jarvis_contracts::now_unix_ms();
        self.store().write(|tx| {
            tx.execute(
                "INSERT INTO permissions(kind, scope, state, updated_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(kind, scope) DO UPDATE SET state=?3, updated_at=?4, expires_at=?5",
                (kind, scope, state, now, expires),
            )?;
            jarvis_store::events::publish_in(
                tx,
                "permissions",
                &format!("permission.{}", state.to_lowercase()),
                json!({"kind": kind, "scope": scope}).to_string().as_bytes(),
            )?;
            Ok(())
        })?;
        if state != "GRANTED" {
            let why = format!("permission {}", state.to_lowercase());
            for l in self.live().values() {
                if l.kind == kind && l.scope_covered_by(scope) {
                    l.halt(&why);
                }
            }
        }
        Ok(())
    }

    /// `GRANTED`, `DENIED`, `REVOKED`, `EXPIRED` or `NONE` (never asked). For a folder, a grant of a
    /// parent folder covers the folders below it.
    pub fn permission_state(&self, kind: &str, scope: &str) -> Result<String, JarvisError> {
        check_scope(kind, scope)?;
        let now = jarvis_contracts::now_unix_ms();
        let rows: Vec<(String, String, Option<i64>)> = self.store().read(|c| {
            c.prepare("SELECT scope, state, expires_at FROM permissions WHERE kind=?1")?
                .query_map([kind], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })?;
        let mut best = "NONE".to_string();
        for (s, state, exp) in rows {
            let applies = if kind == "folder" {
                folder_covers(&s, scope)
            } else {
                s == scope
            };
            if !applies {
                continue;
            }
            let eff = match (state.as_str(), exp) {
                ("GRANTED", Some(e)) if e <= now => "EXPIRED".to_string(),
                _ => state,
            };
            // A refusal anywhere on the path beats a grant: DENIED/REVOKED > EXPIRED > GRANTED > NONE.
            let rank = |x: &str| match x {
                "DENIED" | "REVOKED" => 3,
                "EXPIRED" => 2,
                "GRANTED" => 1,
                _ => 0,
            };
            if rank(&eff) > rank(&best) || (best == "NONE" && rank(&eff) > 0) {
                best = eff;
            }
        }
        Ok(best)
    }

    /// Open the gate for one capture: refused unless the permission is live right now. Returns a
    /// ticket whose flag is set when the capture must stop.
    pub fn capture_begin(&self, kind: &str, scope: &str) -> Result<CaptureTicket, JarvisError> {
        match self.permission_state(kind, scope)?.as_str() {
            "GRANTED" => {}
            "EXPIRED" => return Err(denied("the permission has expired")),
            "NONE" => return Err(denied("this capture was never allowed")),
            _ => return Err(denied("the owner has not allowed this capture")),
        }
        let id = jarvis_contracts::new_uuid();
        let now = jarvis_contracts::now_unix_ms();
        self.store().write(|tx| {
            tx.execute(
                "INSERT INTO capture_sessions(id, kind, scope, started_at) VALUES (?1, ?2, ?3, ?4)",
                (&id, kind, scope, now),
            )?;
            jarvis_store::events::publish_in(
                tx,
                "capture",
                "capture.started",
                json!({"id": id, "kind": kind}).to_string().as_bytes(),
            )?;
            Ok(())
        })?;
        let stop = Arc::new(AtomicBool::new(false));
        let reason = Arc::new(Mutex::new(String::new()));
        self.live().insert(
            id.clone(),
            Live {
                kind: kind.into(),
                scope: scope.into(),
                stop: stop.clone(),
                reason: reason.clone(),
            },
        );
        // A revocation that landed between the check and the registration must still win.
        if self.permission_state(kind, scope)? != "GRANTED" {
            if let Some(l) = self.live().get(&id) {
                l.halt("permission withdrawn");
            }
        }
        Ok(CaptureTicket { id, stop, reason })
    }

    /// Record the end of a capture (idempotent).
    pub fn capture_end(&self, id: &str, reason: &str) -> Result<(), JarvisError> {
        self.live().remove(id);
        let now = jarvis_contracts::now_unix_ms();
        self.store().write(|tx| {
            let n = tx.execute(
                "UPDATE capture_sessions SET ended_at=?2, end_reason=?3 WHERE id=?1 AND ended_at IS NULL",
                (id, now, reason),
            )?;
            if n == 1 {
                jarvis_store::events::publish_in(
                    tx,
                    "capture",
                    "capture.stopped",
                    json!({"id": id, "reason": reason}).to_string().as_bytes(),
                )?;
            }
            Ok(())
        })
    }

    /// Owner action: the stop control. Always works, also for a capture whose source is busy.
    pub fn stop_capture(&self, id: &str) -> Result<(), JarvisError> {
        match self.live().get(id) {
            Some(l) => {
                l.halt("stopped by the owner");
                Ok(())
            }
            None => Err(bad("no such live capture")),
        }
    }

    /// Open `source` only if the gate allows it, pass its frames to `on_frame` (which may stop it by
    /// returning false) until it ends, is stopped or loses its permission, and always close it.
    pub fn run_capture(
        &self,
        kind: &str,
        scope: &str,
        source: &mut dyn CaptureSource,
        on_frame: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<CaptureReport, JarvisError> {
        let ticket = self.capture_begin(kind, scope)?;
        struct Done<'a> {
            core: &'a Core,
            id: String,
            opened: bool,
            reason: String,
            source: &'a mut dyn CaptureSource,
        }
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                if self.opened {
                    self.source.close();
                }
                let _ = self.core.capture_end(&self.id, &self.reason);
            }
        }
        let mut d = Done {
            core: self,
            id: ticket.id.clone(),
            opened: false,
            reason: "failed".into(),
            source,
        };
        d.source.open()?;
        d.opened = true;
        let mut frames = 0u64;
        let mut last_check = std::time::Instant::now();
        let reason = loop {
            if ticket.stop.load(Ordering::SeqCst) {
                break ticket.reason();
            }
            // Also covers an expiring grant and any change made behind this loop's back.
            if last_check.elapsed() >= Duration::from_millis(250) {
                last_check = std::time::Instant::now();
                let state = self.permission_state(kind, scope)?;
                if state != "GRANTED" {
                    // A revocation is committed a moment before the stop signal is raised, so this check
                    // can see it first: say what it is, the same words the stop signal uses.
                    break if state == "REVOKED" {
                        "permission revoked".to_string()
                    } else {
                        "permission no longer valid".to_string()
                    };
                }
            }
            match d.source.poll(Duration::from_millis(50)) {
                Poll::Frame(f) => {
                    // The flag is checked again so a frame read just before a revocation is not delivered.
                    if ticket.stop.load(Ordering::SeqCst) {
                        break ticket.reason();
                    }
                    frames += 1;
                    if !on_frame(&f) {
                        break "stopped by the consumer".to_string();
                    }
                }
                Poll::Idle => {}
                Poll::End => break "source ended".to_string(),
            }
        };
        d.reason.clone_from(&reason);
        Ok(CaptureReport { frames, reason })
    }

    /// On start: a capture left open by a crash is closed, since nothing is capturing any more.
    pub(crate) fn close_stale_captures(&self) -> Result<(), JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        self.store().write(|tx| {
            tx.execute(
                "UPDATE capture_sessions SET ended_at=?1, end_reason='core restarted' WHERE ended_at IS NULL",
                [now],
            )?;
            Ok(())
        })
    }

    /// What clients show: every live capture and every permission.
    pub fn capture_state(&self) -> Result<Value, JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        self.store().read(|c| {
            let active: Vec<Value> = c
                .prepare("SELECT id, kind, scope, started_at FROM capture_sessions WHERE ended_at IS NULL ORDER BY started_at, rowid")?
                .query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "scope": r.get::<_, String>(2)?, "since": r.get::<_, i64>(3)?})))?
                .collect::<Result<_, _>>()?;
            let permissions: Vec<Value> = c
                .prepare("SELECT kind, scope, state, expires_at FROM permissions ORDER BY kind, scope")?
                .query_map([], |r| {
                    let (state, exp): (String, Option<i64>) = (r.get(2)?, r.get(3)?);
                    let state = if state == "GRANTED" && exp.is_some_and(|e| e <= now) { "EXPIRED".to_string() } else { state };
                    Ok(json!({"kind": r.get::<_, String>(0)?, "scope": r.get::<_, String>(1)?, "state": state, "expires_at": exp}))
                })?
                .collect::<Result<_, _>>()?;
            Ok(json!({"active": active, "permissions": permissions}))
        })
    }

    // ---- retention, export, delete ----

    pub fn set_retention(&self, class: &str, days: Option<i64>) -> Result<(), JarvisError> {
        if !CLASSES.contains(&class) {
            return Err(bad("unknown data class"));
        }
        match days {
            Some(d) if !(1..=3650).contains(&d) => Err(bad("days is 1 to 3650")),
            Some(d) => self.store().write(|tx| {
                tx.execute(
                    "INSERT INTO retention(class, days) VALUES (?1, ?2) ON CONFLICT(class) DO UPDATE SET days=?2",
                    (class, d),
                )?;
                Ok(())
            }),
            None => self.store().write(|tx| {
                tx.execute("DELETE FROM retention WHERE class=?1", [class])?;
                Ok(())
            }),
        }
    }

    pub fn retention(&self) -> Result<Value, JarvisError> {
        self.store().read(|c| {
            let rows: Vec<(String, i64)> = c
                .prepare("SELECT class, days FROM retention")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            let mut m = serde_json::Map::new();
            for class in CLASSES {
                m.insert(
                    (*class).into(),
                    rows.iter()
                        .find(|(k, _)| k == class)
                        .map_or(Value::Null, |(_, d)| json!(d)),
                );
            }
            Ok(Value::Object(m))
        })
    }

    /// Remove what is older than each class's retention (a class with no setting is kept). Returns the
    /// number of items removed per class.
    pub fn apply_retention(&self, now: i64) -> Result<Value, JarvisError> {
        let mut out = serde_json::Map::new();
        for class in CLASSES {
            let days: Option<i64> = self.store().read(|c| {
                c.query_row("SELECT days FROM retention WHERE class=?1", [class], |r| {
                    r.get(0)
                })
                .map(Some)
                .or_else(|e| match e {
                    jarvis_store::rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    e => Err(e),
                })
            })?;
            let Some(days) = days else { continue };
            let cutoff = now - days * 86_400_000;
            let n = match *class {
                "capture_history" => self.store().write(|tx| {
                    tx.execute(
                        "DELETE FROM capture_sessions WHERE ended_at IS NOT NULL AND ended_at < ?1",
                        [cutoff],
                    )
                })?,
                "audio_raw" => self.delete_old_recordings(cutoff)?,
                _ => self.delete_old_messages(cutoff)?,
            };
            out.insert((*class).into(), json!(n));
        }
        if out.values().any(|v| v.as_u64().unwrap_or(0) > 0) {
            self.store().scrub()?;
        }
        Ok(Value::Object(out))
    }

    fn delete_old_recordings(&self, cutoff: i64) -> Result<usize, JarvisError> {
        self.store().write(|tx| {
            let objs: Vec<String> = tx
                .prepare("SELECT object_id FROM audio_recordings WHERE created_at < ?1")?
                .query_map([cutoff], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            tx.execute(
                "DELETE FROM audio_recordings WHERE created_at < ?1",
                [cutoff],
            )?;
            for o in &objs {
                tx.execute("DELETE FROM objects WHERE id=?1", [o])?;
            }
            Ok(objs.len())
        })
    }

    fn delete_old_messages(&self, cutoff: i64) -> Result<usize, JarvisError> {
        self.store().write(|tx| {
            let objs: Vec<String> = tx
                .prepare("SELECT object_id FROM messages WHERE created_at < ?1")?
                .query_map([cutoff], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            tx.execute("DELETE FROM messages WHERE created_at < ?1", [cutoff])?;
            for o in &objs {
                tx.execute("DELETE FROM objects WHERE id=?1", [o])?;
            }
            Ok(objs.len())
        })
    }

    /// Write everything the owner has stored to one JSON file (0600) in `dir` and return its path:
    /// projects with their full conversations and artifacts, permissions, capture history, retention
    /// and connector names and scopes. Credentials and the keys are never in it.
    pub fn export_to(&self, dir: &std::path::Path) -> Result<std::path::PathBuf, JarvisError> {
        use std::io::Write as _;
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let io = |e: std::io::Error| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                format!("export failed: {e}"),
            )
        };
        let projects = self.list_projects()?;
        let mut out_projects = vec![];
        for p in projects.as_array().cloned().unwrap_or_default() {
            let id = p["id"].as_str().unwrap_or_default().to_string();
            let (name, convs, artifacts): ProjectRows =
                self.store().read(|c| {
                    let name: String = c.query_row("SELECT name FROM projects WHERE id=?1", [&id], |r| r.get(0))?;
                    let convs = c
                        .prepare("SELECT id, title FROM conversations WHERE project_id=?1 ORDER BY created_at, rowid")?
                        .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect::<Result<_, _>>()?;
                    let arts = c
                        .prepare("SELECT id, name, media_type, object_id FROM artifacts WHERE project_id=?1 ORDER BY created_at, rowid")?
                        .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                        .collect::<Result<_, _>>()?;
                    Ok((name, convs, arts))
                })?;
            let mut conversations = vec![];
            for (cid, title) in convs {
                let msgs: Vec<(String, String, String, String, i64)> = self.store().read(|c| {
                    c.prepare("SELECT id, role, format, object_id, created_at FROM messages WHERE conversation_id=?1 ORDER BY rowid")?
                        .query_map([&cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
                        .collect()
                })?;
                let mut messages = vec![];
                for (mid, role, format, obj, at) in msgs {
                    let body = self
                        .store()
                        .get_object(&obj)?
                        .map_or(String::new(), |b| String::from_utf8_lossy(&b).into_owned());
                    messages.push(
                        json!({"id": mid, "role": role, "format": format, "body": body, "at": at}),
                    );
                }
                conversations.push(json!({"id": cid, "title": title, "messages": messages}));
            }
            let mut arts = vec![];
            for (aid, aname, media, obj) in artifacts {
                let bytes = self.store().get_object(&obj)?.unwrap_or_default();
                arts.push(json!({"id": aid, "name": aname, "media_type": media, "content_b64": crate::workspace::b64_encode(&bytes)}));
            }
            out_projects.push(
                json!({"id": id, "name": name, "conversations": conversations, "artifacts": arts}),
            );
        }
        let history: Vec<Value> = self.store().read(|c| {
            c.prepare("SELECT id, kind, scope, started_at, ended_at, end_reason FROM capture_sessions ORDER BY started_at, rowid")?
                .query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "scope": r.get::<_, String>(2)?, "started_at": r.get::<_, i64>(3)?, "ended_at": r.get::<_, Option<i64>>(4)?, "reason": r.get::<_, Option<String>>(5)?})))?
                .collect()
        })?;
        let connectors: Vec<Value> = self.store().read(|c| {
            c.prepare("SELECT name, scopes, state FROM connectors ORDER BY name")?
                .query_map([], |r| Ok(json!({"name": r.get::<_, String>(0)?, "scopes": r.get::<_, String>(1)?, "state": r.get::<_, String>(2)?})))?
                .collect()
        })?;
        let recordings: Vec<(String, String, i64, i64)> = self.store().read(|c| {
            c.prepare("SELECT id, object_id, rate, duration_ms FROM audio_recordings ORDER BY created_at, rowid")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })?;
        let mut audio = vec![];
        for (id, obj, rate, ms) in recordings {
            let bytes = self.store().get_object(&obj)?.unwrap_or_default();
            audio.push(json!({"id": id, "rate": rate, "duration_ms": ms, "format": "pcm_s16le_mono", "content_b64": crate::workspace::b64_encode(&bytes)}));
        }
        let doc = json!({
            "format": "jarvis-export-v1",
            "audio_recordings": audio,
            "exported_at": jarvis_contracts::now_unix_ms(),
            "projects": out_projects,
            "permissions": self.capture_state()?["permissions"].clone(),
            "capture_history": history,
            "retention": self.retention()?,
            "connectors": connectors,
        });
        std::fs::create_dir_all(dir).map_err(io)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
        let path = dir.join(format!(
            "jarvis-export-{}.json",
            jarvis_contracts::now_unix_ms()
        ));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .map_err(io)?
            .write_all(
                serde_json::to_string_pretty(&doc)
                    .unwrap_or_default()
                    .as_bytes(),
            )
            .map_err(io)?;
        Ok(path)
    }

    /// Owner action, confirmed with [`DELETE_PHRASE`]: remove every project (conversations, messages,
    /// artifacts, links), the stored content behind them, the progress of their tasks and the capture
    /// history, then scrub the database file. Permissions and retention settings, and the audit trail
    /// (events, approvals, incidents), stay: they are the record of what was allowed and done.
    pub fn delete_my_data(&self, confirm: &str) -> Result<Value, JarvisError> {
        if confirm != DELETE_PHRASE {
            return Err(bad("deleting needs the exact confirmation phrase"));
        }
        let counts = self.store().write(|tx| {
            let objs: Vec<String> = {
                let mut v: Vec<String> = tx
                    .prepare("SELECT object_id FROM messages")?
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<_, _>>()?;
                v.extend(
                    tx.prepare("SELECT object_id FROM artifacts")?
                        .query_map([], |r| r.get::<_, String>(0))?
                        .collect::<Result<Vec<_>, _>>()?,
                );
                v
            };
            let mut objs = objs;
            objs.extend(
                tx.prepare("SELECT object_id FROM audio_recordings")?
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?,
            );
            tx.execute("DELETE FROM audio_recordings", [])?;
            tx.execute(
                "DELETE FROM task_progress WHERE task_id IN (SELECT task_id FROM project_tasks)",
                [],
            )?;
            let projects = tx.execute("DELETE FROM projects", [])?;
            for o in &objs {
                tx.execute("DELETE FROM objects WHERE id=?1", [o])?;
            }
            let history = tx.execute(
                "DELETE FROM capture_sessions WHERE ended_at IS NOT NULL",
                [],
            )?;
            jarvis_store::events::publish_in(
                tx,
                "data",
                "data.deleted",
                json!({"projects": projects, "objects": objs.len(), "capture_history": history})
                    .to_string()
                    .as_bytes(),
            )?;
            Ok(json!({"projects": projects, "objects": objs.len(), "capture_history": history}))
        })?;
        self.store().scrub()?;
        Ok(counts)
    }
}

impl Live {
    fn scope_covered_by(&self, permission_scope: &str) -> bool {
        if self.kind == "folder" {
            folder_covers(permission_scope, &self.scope)
        } else {
            true
        }
    }

    fn halt(&self, why: &str) {
        let mut r = self
            .reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if r.is_empty() {
            *r = why.to_string();
        }
        drop(r);
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The handle of one open capture.
pub struct CaptureTicket {
    pub id: String,
    stop: Arc<AtomicBool>,
    reason: Arc<Mutex<String>>,
}

impl CaptureTicket {
    pub fn must_stop(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> String {
        self.reason
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

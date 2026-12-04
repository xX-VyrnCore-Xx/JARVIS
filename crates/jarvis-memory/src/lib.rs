//! Memory engine (M6 slice S1, REQ-MEMORY-001 and the intake half of REQ-MEMORY-002).
//! A candidate memory is classified (type, scope, sensitivity, provenance, confidence), checked
//! (no secrets, an authorized source, an actor allowed to write that type in that scope) and stored
//! once: the same text again only adds a source link. Rejections never echo the offending value
//! and leave nothing behind.

mod index;
mod search;
mod types;

pub use search::{expire_backups, Hit, Query, Via};

pub use types::{MemType, Meta, Sensitivity, Writers};

/// Whether a statement about a subject is the one in force, one of several unresolved
/// alternatives, or history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Current,
    Alternative,
    Superseded,
}

impl State {
    fn from_name(s: &str) -> Self {
        match s {
            "alternative" => Self::Alternative,
            "superseded" => Self::Superseded,
            _ => Self::Current,
        }
    }
}

/// What a new statement about a subject means. The owner's own statement replaces what was there;
/// something merely observed (from a conversation or a tool) never overrides it, it is kept next
/// to it until the owner decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Replace,
    Observe,
}

#[derive(Debug)]
pub enum Current {
    None,
    One(Item),
    Conflict(Vec<Item>),
}

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

pub const OWNER: &str = "owner";
pub const MAX_BODY: usize = 8 * 1024;
const MAX_ID: usize = 200;

/// A proposed memory, before any check.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub kind: MemType,
    /// `owner`, `agent:<id>` or `shared:<name>`.
    pub scope: String,
    /// Who is writing: `owner` or `agent:<id>`.
    pub actor: String,
    pub body: String,
    /// `<kind>:<id>`, the kind being one the engine was told to trust.
    pub source: String,
    pub confidence: u8,
    pub sensitivity: Sensitivity,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Outcome {
    pub id: String,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub kind: MemType,
    pub scope: String,
    pub body: String,
    pub sources: Vec<String>,
    pub confidence: u8,
    pub sensitivity: Sensitivity,
    pub created_at: i64,
    pub valid_from: i64,
    pub valid_to: Option<i64>,
    pub retain_until: Option<i64>,
    pub subject: Option<String>,
    pub state: State,
    pub supersedes: Option<String>,
}

pub struct Memory<'a> {
    store: &'a Store,
    trusted: Vec<String>,
}

pub(crate) fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
pub(crate) fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

pub(crate) fn ident_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_ID && !s.chars().any(char::is_control)
}

/// `owner`, `agent:<id>` or `shared:<name>`.
pub(crate) fn scope_ok(s: &str) -> bool {
    s == OWNER
        || s.strip_prefix("agent:").is_some_and(ident_ok)
        || s.strip_prefix("shared:").is_some_and(ident_ok)
}

pub(crate) fn actor_ok(s: &str) -> bool {
    s == OWNER || s.strip_prefix("agent:").is_some_and(ident_ok)
}

/// Whitespace-normalized text, so spacing alone never makes a second memory.
pub(crate) fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `version` counts the earlier rows with the same text, so restating something that was replaced
/// is a new row and the old interval stays as it was.
fn item_id(scope: &str, kind: MemType, body: &str, version: i64) -> String {
    let mut h = Sha256::new();
    for part in [scope, kind.name(), body] {
        h.update(part.as_bytes());
        h.update([0]);
    }
    h.update(version.to_be_bytes());
    let d = h.finalize();
    let hex: String = d[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("mem-{hex}")
}

impl<'a> Memory<'a> {
    /// `trusted` lists the source kinds that may teach this engine (for example `user`).
    pub fn new(store: &'a Store, trusted: &[&str]) -> Self {
        Self {
            store,
            trusted: trusted.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn check(&self, c: &Candidate) -> Result<String, JarvisError> {
        if !actor_ok(&c.actor) {
            return Err(invalid("actor must be owner or agent:<id>"));
        }
        if !scope_ok(&c.scope) {
            return Err(invalid("scope must be owner, agent:<id> or shared:<name>"));
        }
        if c.confidence > 100 {
            return Err(invalid("confidence is 0 to 100"));
        }
        let body = normalize(&c.body);
        if body.is_empty() || body.len() > MAX_BODY || body.chars().any(char::is_control) {
            return Err(invalid(
                "memory text must be 1 to 8192 characters without control characters",
            ));
        }
        match c.source.split_once(':') {
            Some((k, id)) if ident_ok(id) && self.trusted.iter().any(|t| t == k) => {}
            Some((k, id)) if ident_ok(id) && ident_ok(k) => {
                return Err(denied("source is not authorized to teach memory"))
            }
            _ => return Err(invalid("source must be <kind>:<id>")),
        }
        let allowed = match c.kind.meta().writers {
            Writers::Owner => c.actor == OWNER,
            Writers::OwnerOrAgent => c.actor == OWNER || c.actor == c.scope,
        };
        if !allowed {
            return Err(denied(
                "this actor may not write this memory type in this scope",
            ));
        }
        if !jarvis_privacy::patterns::secret_spans(&body).is_empty() {
            return Err(invalid(
                "memory text looks like a secret and was not stored",
            ));
        }
        Ok(body)
    }

    /// Classify, check and store a candidate that is not about a particular subject. A repeat of
    /// the same text in the same scope and type adds a source link and keeps the higher confidence.
    pub fn propose(&self, c: &Candidate, now: i64) -> Result<Outcome, JarvisError> {
        self.put(c, None, Intent::Observe, now)
    }

    /// Record a statement about a subject (for example `editor`), such as a preference.
    /// `Replace` makes it the current one and closes what was current or contested, leaving it as
    /// history. `Observe` never overrides: if it disagrees with what is there, both are kept as
    /// alternatives until the owner resolves them.
    pub fn state(
        &self,
        c: &Candidate,
        subject: &str,
        intent: Intent,
        now: i64,
    ) -> Result<Outcome, JarvisError> {
        if !ident_ok(subject) {
            return Err(invalid(
                "subject must be 1 to 200 characters without control characters",
            ));
        }
        self.put(c, Some(subject), intent, now)
    }

    fn put(
        &self,
        c: &Candidate,
        subject: Option<&str>,
        intent: Intent,
        now: i64,
    ) -> Result<Outcome, JarvisError> {
        let body = self.check(c)?;
        let meta = c.kind.meta();
        let sens = c.sensitivity.max(meta.min_sensitivity) as i64;
        let retain = meta.retention_ms.map(|r| now + r);
        self.store.write(|tx| {
            // The newest row with this exact text in this scope and type.
            let existing: Option<(String, String)> = tx
                .query_row(
                    "SELECT id, state FROM mem_items WHERE scope = ?1 AND kind = ?2 AND body = ?3
                     ORDER BY valid_from DESC, rowid DESC LIMIT 1",
                    params![c.scope, c.kind.name(), body],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let open: Vec<String> = match subject {
                Some(k) => {
                    let mut st = tx.prepare(
                        "SELECT id FROM mem_items WHERE scope = ?1 AND subject = ?2
                         AND state IN ('current', 'alternative') ORDER BY valid_from, rowid",
                    )?;
                    let rows = st.query_map(params![c.scope, k], |r| r.get(0))?;
                    rows.collect::<rusqlite::Result<_>>()?
                }
                None => vec![],
            };
            let replace = subject.is_some() && intent == Intent::Replace;
            // A closed statement is only brought back by the owner saying it again, and then as
            // a new row.
            let target = match &existing {
                Some((_, st)) if st == "superseded" && replace => None,
                other => other.clone(),
            };
            let close = |except: Option<&str>| -> rusqlite::Result<()> {
                for id in open.iter().filter(|i| Some(i.as_str()) != except) {
                    tx.execute(
                        "UPDATE mem_items SET state = 'superseded', valid_to = ?2 WHERE id = ?1",
                        params![id, now],
                    )?;
                }
                Ok(())
            };
            let (id, created) = if let Some((id, st)) = target {
                tx.execute(
                    "UPDATE mem_items SET confidence = MAX(confidence, ?2), sensitivity = MAX(sensitivity, ?3) WHERE id = ?1",
                    params![id, i64::from(c.confidence), sens],
                )?;
                if replace && st == "alternative" {
                    close(Some(&id))?;
                    tx.execute("UPDATE mem_items SET state = 'current', supersedes = ?2 WHERE id = ?1", params![id, open.iter().find(|i| **i != id)])?;
                }
                (id, false)
            } else {
                let version: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM mem_items WHERE scope = ?1 AND kind = ?2 AND body = ?3",
                    params![c.scope, c.kind.name(), body],
                    |r| r.get(0),
                )?;
                let id = item_id(&c.scope, c.kind, &body, version);
                let (state, supersedes) = if open.is_empty() {
                    ("current", None)
                } else if replace {
                    close(None)?;
                    ("current", open.first().cloned())
                } else {
                    tx.execute(
                        "UPDATE mem_items SET state = 'alternative' WHERE scope = ?1 AND subject = ?2 AND state = 'current'",
                        params![c.scope, subject],
                    )?;
                    ("alternative", None)
                };
                tx.execute(
                    "INSERT INTO mem_items(id, kind, scope, body, confidence, sensitivity, created_at, valid_from, retain_until, subject, supersedes, state)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8, ?9, ?10, ?11)",
                    params![id, c.kind.name(), c.scope, body, i64::from(c.confidence), sens, now, retain, subject, supersedes, state],
                )?;
                index::add(tx, &id, &body)?;
                (id, true)
            };
            tx.execute(
                "INSERT OR IGNORE INTO mem_sources(item_id, source, at) VALUES (?1, ?2, ?3)",
                params![id, c.source, now],
            )?;
            Ok(Outcome { id, created })
        })
    }

    /// What is in force for a subject: nothing, one statement, or several unresolved alternatives.
    pub fn current(&self, scope: &str, subject: &str) -> Result<Current, JarvisError> {
        let mut v = self.items(
            "SELECT id FROM mem_items WHERE scope = ?1 AND subject = ?2 AND state IN ('current', 'alternative') ORDER BY valid_from, rowid",
            params![scope, subject],
        )?;
        Ok(match v.len() {
            0 => Current::None,
            1 if v[0].state == State::Current => Current::One(v.remove(0)),
            _ => Current::Conflict(v),
        })
    }

    /// Every statement about a subject, oldest first, closed ones included.
    pub fn history(&self, scope: &str, subject: &str) -> Result<Vec<Item>, JarvisError> {
        self.items(
            "SELECT id FROM mem_items WHERE scope = ?1 AND subject = ?2 ORDER BY valid_from, rowid",
            params![scope, subject],
        )
    }

    /// What was in force at time `t` (more than one entry means it was contested then).
    pub fn as_of(&self, scope: &str, subject: &str, t: i64) -> Result<Vec<Item>, JarvisError> {
        self.items(
            "SELECT id FROM mem_items WHERE scope = ?1 AND subject = ?2 AND valid_from <= ?3
             AND (valid_to IS NULL OR ?3 < valid_to) ORDER BY valid_from, rowid",
            params![scope, subject, t],
        )
    }

    /// The owner picks one of the open alternatives; the others stay as history.
    pub fn resolve(
        &self,
        scope: &str,
        subject: &str,
        winner: &str,
        actor: &str,
        now: i64,
    ) -> Result<(), JarvisError> {
        if actor != OWNER {
            return Err(denied("only the owner resolves a contradiction"));
        }
        self.store.write(|tx| {
            let open: Vec<String> = {
                let mut st = tx.prepare(
                    "SELECT id FROM mem_items WHERE scope = ?1 AND subject = ?2 AND state = 'alternative' ORDER BY valid_from, rowid",
                )?;
                let rows = st.query_map(params![scope, subject], |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            if !open.iter().any(|i| i == winner) {
                return Ok(Err(invalid("that is not an open alternative for this subject")));
            }
            for id in open.iter().filter(|i| *i != winner) {
                tx.execute(
                    "UPDATE mem_items SET state = 'superseded', valid_to = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
            }
            tx.execute(
                "UPDATE mem_items SET state = 'current', supersedes = ?2 WHERE id = ?1",
                params![winner, open.iter().find(|i| *i != winner)],
            )?;
            Ok(Ok(()))
        })?
    }

    fn items(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<Item>, JarvisError> {
        self.store.read(|conn| {
            let ids: Vec<String> = {
                let mut st = conn.prepare(sql)?;
                let rows = st.query_map(p, |r| r.get(0))?;
                rows.collect::<rusqlite::Result<_>>()?
            };
            let mut out = Vec::new();
            for id in ids {
                if let Some(i) = load(conn, &id)? {
                    out.push(i);
                }
            }
            Ok(out)
        })
    }

    pub fn get(&self, id: &str) -> Result<Option<Item>, JarvisError> {
        self.store.read(|conn| load(conn, id))
    }
}

pub(crate) fn load(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<Item>> {
    let row = conn
        .query_row(
            "SELECT kind, scope, body, confidence, sensitivity, created_at, valid_from, valid_to, retain_until, subject, state, supersedes
             FROM mem_items WHERE id = ?1",
            [id],
            |r| {
                Ok(Item {
                    id: id.to_string(),
                    kind: MemType::from_name(&r.get::<_, String>(0)?).unwrap_or(MemType::Semantic),
                    scope: r.get(1)?,
                    body: r.get(2)?,
                    sources: vec![],
                    confidence: u8::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
                    sensitivity: Sensitivity::from_rank(r.get(4)?),
                    created_at: r.get(5)?,
                    valid_from: r.get(6)?,
                    valid_to: r.get(7)?,
                    retain_until: r.get(8)?,
                    subject: r.get(9)?,
                    state: State::from_name(&r.get::<_, String>(10)?),
                    supersedes: r.get(11)?,
                })
            },
        )
        .optional()?;
    let Some(mut item) = row else { return Ok(None) };
    let mut st =
        conn.prepare("SELECT source FROM mem_sources WHERE item_id = ?1 ORDER BY source")?;
    item.sources = st
        .query_map([id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(item))
}

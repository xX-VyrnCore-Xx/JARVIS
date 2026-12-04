//! Memory engine (M6 slice S1, REQ-MEMORY-001 and the intake half of REQ-MEMORY-002).
//! A candidate memory is classified (type, scope, sensitivity, provenance, confidence), checked
//! (no secrets, an authorized source, an actor allowed to write that type in that scope) and stored
//! once: the same text again only adds a source link. Rejections never echo the offending value
//! and leave nothing behind.

mod types;

pub use types::{MemType, Meta, Sensitivity, Writers};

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
}

pub struct Memory<'a> {
    store: &'a Store,
    trusted: Vec<String>,
}

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

fn ident_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= MAX_ID && !s.chars().any(char::is_control)
}

/// `owner`, `agent:<id>` or `shared:<name>`.
fn scope_ok(s: &str) -> bool {
    s == OWNER
        || s.strip_prefix("agent:").is_some_and(ident_ok)
        || s.strip_prefix("shared:").is_some_and(ident_ok)
}

fn actor_ok(s: &str) -> bool {
    s == OWNER || s.strip_prefix("agent:").is_some_and(ident_ok)
}

/// Whitespace-normalized text, so spacing alone never makes a second memory.
fn normalize(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn item_id(scope: &str, kind: MemType, body: &str) -> String {
    let mut h = Sha256::new();
    for part in [scope, kind.name(), body] {
        h.update(part.as_bytes());
        h.update([0]);
    }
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

    /// Classify, check and store a candidate. A repeat of the same text in the same scope and type
    /// adds a source link and keeps the higher confidence.
    pub fn propose(&self, c: &Candidate, now: i64) -> Result<Outcome, JarvisError> {
        let body = self.check(c)?;
        let meta = c.kind.meta();
        let id = item_id(&c.scope, c.kind, &body);
        let sens = c.sensitivity.max(meta.min_sensitivity);
        let retain = meta.retention_ms.map(|r| now + r);
        self.store
            .write(|tx| {
                let exists: Option<i64> = tx
                    .query_row("SELECT confidence FROM mem_items WHERE id = ?1", [&id], |r| r.get(0))
                    .optional()?;
                let created = exists.is_none();
                if created {
                    tx.execute(
                        "INSERT INTO mem_items(id, kind, scope, body, confidence, sensitivity, created_at, valid_from, retain_until)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7, ?8)",
                        params![id, c.kind.name(), c.scope, body, i64::from(c.confidence), sens as i64, now, retain],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE mem_items SET confidence = MAX(confidence, ?2), sensitivity = MAX(sensitivity, ?3) WHERE id = ?1",
                        params![id, i64::from(c.confidence), sens as i64],
                    )?;
                }
                tx.execute(
                    "INSERT OR IGNORE INTO mem_sources(item_id, source, at) VALUES (?1, ?2, ?3)",
                    params![id, c.source, now],
                )?;
                Ok(Outcome { id: id.clone(), created })
            })
    }

    pub fn get(&self, id: &str) -> Result<Option<Item>, JarvisError> {
        self.store
            .read(|conn| {
                let row = conn
                    .query_row(
                        "SELECT kind, scope, body, confidence, sensitivity, created_at, valid_from, valid_to, retain_until
                         FROM mem_items WHERE id = ?1",
                        [id],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, i64>(3)?,
                                r.get::<_, i64>(4)?,
                                r.get::<_, i64>(5)?,
                                r.get::<_, i64>(6)?,
                                r.get::<_, Option<i64>>(7)?,
                                r.get::<_, Option<i64>>(8)?,
                            ))
                        },
                    )
                    .optional()?;
                let Some((kind, scope, body, conf, sens, created_at, valid_from, valid_to, retain_until)) = row
                else {
                    return Ok(None);
                };
                let mut st = conn.prepare("SELECT source FROM mem_sources WHERE item_id = ?1 ORDER BY source")?;
                let sources = st
                    .query_map([id], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                Ok(Some(Item {
                    id: id.to_string(),
                    kind: MemType::from_name(&kind).unwrap_or(MemType::Semantic),
                    scope,
                    body,
                    sources,
                    confidence: u8::try_from(conf).unwrap_or(0),
                    sensitivity: Sensitivity::from_rank(sens),
                    created_at,
                    valid_from,
                    valid_to,
                    retain_until,
                }))
            })
    }
}

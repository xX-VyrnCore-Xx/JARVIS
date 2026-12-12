//! Dot's inbox (ADR-044): short notes the assistant leaves for the owner. A note is text only. It cannot
//! carry an action in this slice, and nothing here reads a source or calls a model. The owner reads notes and
//! dismisses them. Only the core adds a note, through [`Core::dot_note`]; the text is limited and has no
//! control characters (a body may have newlines), so a note can never smuggle in markup that acts.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};

const MAX_TITLE: usize = 120;
const MAX_BODY: usize = 600;
const MAX_SOURCES: usize = 5;
const MAX_SOURCE: usize = 40;
const MAX_OPEN: i64 = 200;
/// The kinds a note can have; the apps show a fixed word for each.
const KINDS: [&str; 3] = ["note", "reminder", "suggestion"];

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

impl Core {
    /// Adds a note to the inbox. Refused when the text is empty, too long or has control characters, or when
    /// 200 notes are already waiting.
    pub fn dot_note(
        &self,
        kind: &str,
        title: &str,
        body: &str,
        sources: &[&str],
    ) -> Result<String, JarvisError> {
        self.admit()?;
        if !KINDS.contains(&kind) {
            return Err(invalid("unknown kind of note"));
        }
        let title = title.trim();
        let body = body.trim();
        if title.is_empty()
            || title.chars().count() > MAX_TITLE
            || title.chars().any(char::is_control)
        {
            return Err(invalid(
                "the title is 1 to 120 characters without control characters",
            ));
        }
        if body.chars().count() > MAX_BODY || body.chars().any(|c| c.is_control() && c != '\n') {
            return Err(invalid("the text is at most 600 characters, newlines only"));
        }
        if sources.len() > MAX_SOURCES
            || sources.iter().any(|s| {
                s.is_empty() || s.chars().count() > MAX_SOURCE || s.chars().any(char::is_control)
            })
        {
            return Err(invalid("up to 5 short sources"));
        }
        let open: i64 = self.store.read(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM dot_inbox WHERE dismissed = 0",
                [],
                |r| r.get(0),
            )
        })?;
        if open >= MAX_OPEN {
            return Err(invalid("the inbox is full: dismiss some notes first"));
        }
        let id = format!("dot-{}", &jarvis_contracts::new_uuid()[..8]);
        let now = jarvis_contracts::now_unix_ms();
        let src = json!(sources).to_string();
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO dot_inbox(id, created_at, kind, title, body, sources) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                jarvis_store::rusqlite::params![id, now, kind, title, body, src],
            )
        })?;
        Ok(id)
    }

    /// Turns each reminder that has come due into one inbox note, once. Quiet when the inbox is full: the
    /// reminder stays unannounced and is tried again after the owner dismisses some notes.
    fn announce_due_reminders(&self) -> Result<(), JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        let due: Vec<(String, String)> = self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT id, text FROM reminders WHERE done = 0 AND announced = 0 AND due_at <= ?1 ORDER BY due_at LIMIT 20",
            )?;
            let rows = st.query_map([now], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<Vec<_>, _>>()
        })?;
        for (id, text) in due {
            let title: String = text
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_TITLE)
                .collect();
            let title = if title.trim().is_empty() {
                "A reminder is due".to_string()
            } else {
                title
            };
            if self
                .dot_note(
                    "reminder",
                    &title,
                    "This reminder is due now.",
                    &["reminders"],
                )
                .is_err()
            {
                break;
            }
            self.store.write(|tx| {
                tx.execute("UPDATE reminders SET announced = 1 WHERE id = ?1", [&id])
            })?;
        }
        Ok(())
    }

    /// The notes still waiting, newest first. Reading the inbox first announces any reminder that came due.
    pub fn dot_inbox(&self) -> Result<Value, JarvisError> {
        self.announce_due_reminders()?;
        self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT id, created_at, kind, title, body, sources FROM dot_inbox WHERE dismissed = 0 ORDER BY created_at DESC, id LIMIT 50",
            )?;
            let rows = st.query_map([], |r| {
                let sources: Value =
                    serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_else(|_| json!([]));
                Ok(json!({"id": r.get::<_, String>(0)?, "at": r.get::<_, i64>(1)?, "kind": r.get::<_, String>(2)?, "title": r.get::<_, String>(3)?, "body": r.get::<_, String>(4)?, "sources": sources}))
            })?;
            rows.collect::<Result<Vec<_>, _>>().map(Value::Array)
        })
    }

    /// The owner dismisses a note. Their own action, so it needs no approval.
    pub fn dot_dismiss(&self, id: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        self.store
            .write(|tx| tx.execute("UPDATE dot_inbox SET dismissed = 1 WHERE id = ?1", [id]))?;
        Ok(json!({"dismissed": id}))
    }
}

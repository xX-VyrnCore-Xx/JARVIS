//! Learning from outcomes (M10, owner-approved design of 2026-12-05). Only when the owner has allowed
//! the `outcomes` scope, and only for what happens after that moment, JARVIS keeps one row per
//! finished task or tool call: when, where it came from, a label from a fixed vocabulary (the tool's
//! id, or the origin and priority of a task) and how it ended. No text, no path, no content and no
//! result is ever read or kept. Rows older than 90 days are deleted, at most 10 000 are kept, the
//! owner can delete them all at any time, withdrawing the permission stops collection at once, and
//! safe mode collects nothing. Nothing is sent anywhere and nothing is trained.

use crate::Core;
use jarvis_contracts::JarvisError;
use jarvis_store::rusqlite::{params, OptionalExtension, Transaction};
use serde_json::{json, Value};

pub const SCOPE: &str = "outcomes";
pub const KEEP_DAYS: i64 = 90;
pub const MAX_ROWS: i64 = 10_000;
const BATCH: i64 = 500;
const TERMINAL: &str = "('DONE','CANCELLED','DEADLINE_EXCEEDED')";

/// A label is a short word made of letters, digits and `._:-`; anything else becomes `_`.
fn label(s: &str) -> String {
    s.chars()
        .take(60)
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._:-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Start counting from now: the current end of each source is marked, so nothing earlier is read.
fn baseline(tx: &Transaction<'_>, now: i64) -> jarvis_store::rusqlite::Result<()> {
    tx.execute(
        "INSERT OR REPLACE INTO learn_mark(source, last_id) VALUES ('since', ?1)",
        [now],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO learn_mark(source, last_id) SELECT 'tool', COALESCE(MAX(id), 0) FROM tool_audit",
        [],
    )?;
    tx.execute(
        &format!("INSERT OR IGNORE INTO learn_seen(task_id) SELECT id FROM tasks WHERE state IN {TERMINAL}"),
        [],
    )?;
    Ok(())
}

impl Core {
    fn outcomes_allowed(&self) -> Result<bool, JarvisError> {
        self.store.read(|c| {
            Ok(c.query_row(
                "SELECT granted FROM learn_consent WHERE scope = ?1",
                [SCOPE],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
                == 1)
        })
    }

    /// Keep the outcome of what finished since the owner allowed it. Returns how many rows were added.
    /// Does nothing without the permission, in safe mode, or when full.
    pub(crate) fn collect_outcomes(&self) -> Result<i64, JarvisError> {
        if !self.outcomes_allowed()? || self.admit().is_err() {
            return Ok(0);
        }
        let now = jarvis_contracts::now_unix_ms();
        self.store.write(|tx| {
            tx.execute("DELETE FROM learn_outcomes WHERE at < ?1", [now - KEEP_DAYS * 86_400_000])?;
            let since: Option<i64> = tx
                .query_row("SELECT last_id FROM learn_mark WHERE source = 'since'", [], |r| r.get(0))
                .optional()?;
            if since.is_none() {
                baseline(tx, now)?;
                return Ok(0);
            }
            let have: i64 = tx.query_row("SELECT COUNT(*) FROM learn_outcomes", [], |r| r.get(0))?;
            let mut room = (MAX_ROWS - have).clamp(0, BATCH);
            let mut added = 0;
            if room > 0 {
                let last: i64 = tx.query_row("SELECT last_id FROM learn_mark WHERE source = 'tool'", [], |r| r.get(0))?;
                let rows: Vec<(i64, i64, String, String)> = tx
                    .prepare("SELECT id, at, tool, outcome FROM tool_audit WHERE id > ?1 ORDER BY id LIMIT ?2")?
                    .query_map(params![last, room], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<Result<_, _>>()?;
                for (id, at, tool, outcome) in &rows {
                    tx.execute(
                        "INSERT INTO learn_outcomes(at, source, label, outcome) VALUES (?1, 'tool', ?2, ?3)",
                        params![at, label(tool), label(outcome)],
                    )?;
                    tx.execute("UPDATE learn_mark SET last_id = ?1 WHERE source = 'tool'", [id])?;
                }
                added += i64::try_from(rows.len()).unwrap_or(0);
                room -= i64::try_from(rows.len()).unwrap_or(0);
            }
            if room > 0 {
                let rows: Vec<(String, String, String, String)> = tx
                    .prepare(&format!(
                        "SELECT id, state, origin, priority FROM tasks WHERE state IN {TERMINAL}
                         AND id NOT IN (SELECT task_id FROM learn_seen) LIMIT ?1"
                    ))?
                    .query_map([room], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                    .collect::<Result<_, _>>()?;
                for (id, state, origin, priority) in &rows {
                    tx.execute(
                        "INSERT INTO learn_outcomes(at, source, label, outcome) VALUES (?1, 'task', ?2, ?3)",
                        params![now, label(&format!("{origin}:{priority}").to_lowercase()), label(&state.to_lowercase())],
                    )?;
                    tx.execute("INSERT OR IGNORE INTO learn_seen(task_id) VALUES (?1)", [id])?;
                }
                added += i64::try_from(rows.len()).unwrap_or(0);
            }
            Ok(added)
        })
    }

    /// The permission changed: allowing starts counting from now, withdrawing forgets where it was.
    pub(crate) fn outcomes_consent_changed(&self, granted: bool) -> Result<(), JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        self.store.write(|tx| {
            if granted {
                let has: Option<i64> = tx
                    .query_row(
                        "SELECT last_id FROM learn_mark WHERE source = 'since'",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                if has.is_none() {
                    baseline(tx, now)?;
                }
            } else {
                tx.execute(
                    "DELETE FROM learn_mark WHERE source IN ('since', 'tool')",
                    [],
                )?;
            }
            Ok(())
        })
    }

    /// Delete everything collected. Counting then continues from now, never from the past.
    pub fn learning_delete(&self) -> Result<Value, JarvisError> {
        let allowed = self.outcomes_allowed()?;
        let now = jarvis_contracts::now_unix_ms();
        self.store.write(|tx| {
            tx.execute("DELETE FROM learn_outcomes", [])?;
            if allowed {
                baseline(tx, now)?;
            }
            Ok(())
        })?;
        self.learning_view()
    }

    /// Counts only, never a row.
    pub(crate) fn outcomes_summary(&self) -> Result<Value, JarvisError> {
        self.store.read(|c| {
            let (count, newest): (i64, Option<i64>) =
                c.query_row("SELECT COUNT(*), MAX(at) FROM learn_outcomes", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let since: Option<i64> = c
                .query_row("SELECT last_id FROM learn_mark WHERE source = 'since'", [], |r| r.get(0))
                .optional()?;
            Ok(json!({"count": count, "since": since, "newest": newest, "keep_days": KEEP_DAYS, "limit": MAX_ROWS}))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn a_label_is_a_short_plain_word() {
        assert_eq!(label("fs.list"), "fs.list");
        assert_eq!(label("owner:interactive"), "owner:interactive");
        assert_eq!(
            label("/Users/me/secret file.txt"),
            "_Users_me_secret_file.txt"
        );
        assert_eq!(label(&"a".repeat(200)).len(), 60);
    }
}

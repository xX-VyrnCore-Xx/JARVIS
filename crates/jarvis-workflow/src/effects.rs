//! Effects of steps (REQ-WORKFLOW-002): every effect has an idempotency key and a durable intent
//! record written before it is dispatched and a result record after. An outcome that is not known
//! (network loss, crash after dispatch) is never retried blindly: an unsafe effect goes to an open
//! reconciliation that only the owner closes; a safe one is retried with the same key.
//! Compensation is explicit and refused for effects declared irreversible.

use crate::Engine;
use jarvis_contracts::{new_uuid, ErrorCode, JarvisError};
use rusqlite::{params, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

/// What the remote side did, as far as the core can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Applied; the text is the result to record.
    Done(String),
    /// Definitely not applied (the remote said no before doing anything).
    Failed(String),
    /// The request left but the answer was lost: the effect may or may not have happened.
    Lost,
}

pub trait Effector {
    /// Send the effect. `key` must be passed to the remote side as its idempotency key.
    fn dispatch(&self, tool: &str, args: &str, key: &str) -> Outcome;
}

pub struct EffectSpec<'a> {
    pub run: &'a str,
    pub step: &'a str,
    pub key: &'a str,
    pub tool: &'a str,
    pub args: &'a str,
    /// Repeating it with the same key is harmless (a read, or an idempotent write).
    pub safe: bool,
    /// A compensating action exists and may be called.
    pub reversible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciliation {
    pub id: String,
    pub step: String,
    pub key: String,
    pub reason: String,
}

fn err(code: ErrorCode, m: &str) -> JarvisError {
    JarvisError::new(code, m)
}

fn hash(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Open a reconciliation for an effect unless one is already open for that key.
pub(crate) fn open(
    tx: &Transaction<'_>,
    run: &str,
    step: &str,
    key: &str,
    reason: &str,
    now: i64,
) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO wf_reconciliations(id, run_id, step, key, reason, state, created_at) VALUES (?1,?2,?3,?4,?5,'OPEN',?6)",
        params![new_uuid(), run, step, key, reason, now],
    )?;
    Ok(())
}

enum Plan {
    Return(String),
    Dispatch,
    Refuse(&'static str),
    Invalid(&'static str),
}

impl Engine<'_> {
    pub fn effect(
        &self,
        s: &EffectSpec<'_>,
        ef: &dyn Effector,
        now_ms: i64,
    ) -> Result<String, JarvisError> {
        if s.key.is_empty() || s.key.len() > 128 || s.tool.is_empty() {
            return Err(err(
                ErrorCode::InvalidArgument,
                "an effect needs a key and a tool",
            ));
        }
        let ah = hash(s.args);
        let plan = self.store.write(|tx| {
            let row: Option<(String, String, String, Option<String>)> = tx
                .query_row(
                    "SELECT status, tool, arg_hash, result FROM wf_effects WHERE run_id = ?1 AND key = ?2",
                    params![s.run, s.key],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let Some((status, tool, arg_hash, result)) = row else {
                tx.execute(
                    "INSERT INTO wf_effects(run_id, key, step, tool, arg_hash, safe, reversible, status, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,'INTENT',?8)",
                    params![s.run, s.key, s.step, s.tool, ah, s.safe, s.reversible, now_ms],
                )?;
                return Ok(Plan::Dispatch);
            };
            if tool != s.tool || arg_hash != ah {
                return Ok(Plan::Invalid("this key was used for a different effect"));
            }
            Ok(match status.as_str() {
                "DONE" => Plan::Return(result.unwrap_or_default()),
                "COMPENSATED" => Plan::Invalid("this key was already used and compensated"),
                _ if s.safe => {
                    tx.execute("UPDATE wf_effects SET status = 'INTENT' WHERE run_id = ?1 AND key = ?2", params![s.run, s.key])?;
                    Plan::Dispatch
                }
                _ => {
                    open(tx, s.run, s.step, s.key, "an earlier attempt has an unknown outcome", now_ms)?;
                    Plan::Refuse("outcome unknown; reconciliation is open")
                }
            })
        })?;
        match plan {
            Plan::Return(r) => return Ok(r),
            Plan::Invalid(m) => return Err(err(ErrorCode::InvalidArgument, m)),
            Plan::Refuse(m) => return Err(err(ErrorCode::CapabilityUnavailable, m)),
            Plan::Dispatch => {}
        }
        let out = ef.dispatch(s.tool, s.args, s.key);
        self.store.write(|tx| {
            match &out {
                Outcome::Done(r) => {
                    tx.execute("UPDATE wf_effects SET status = 'DONE', result = ?3 WHERE run_id = ?1 AND key = ?2", params![s.run, s.key, r])?;
                }
                Outcome::Failed(_) => {
                    tx.execute("DELETE FROM wf_effects WHERE run_id = ?1 AND key = ?2 AND status = 'INTENT'", params![s.run, s.key])?;
                }
                Outcome::Lost => {
                    tx.execute("UPDATE wf_effects SET status = 'UNKNOWN' WHERE run_id = ?1 AND key = ?2", params![s.run, s.key])?;
                    if !s.safe {
                        open(tx, s.run, s.step, s.key, "the answer was lost after dispatch", now_ms)?;
                    }
                }
            }
            Ok(())
        })?;
        match out {
            Outcome::Done(r) => Ok(r),
            Outcome::Failed(_) => Err(err(ErrorCode::CapabilityUnavailable, "effect failed")),
            Outcome::Lost if s.safe => Err(err(
                ErrorCode::CapabilityUnavailable,
                "outcome unknown; will retry with the same key",
            )),
            Outcome::Lost => Err(err(
                ErrorCode::CapabilityUnavailable,
                "outcome unknown; reconciliation is open",
            )),
        }
    }

    pub fn open_reconciliations(&self, run: &str) -> Result<Vec<Reconciliation>, JarvisError> {
        self.store.read(|c| {
            let mut q = c.prepare("SELECT id, step, key, reason FROM wf_reconciliations WHERE run_id = ?1 AND state = 'OPEN' ORDER BY created_at, id")?;
            let rows = q
                .query_map(params![run], |r| Ok(Reconciliation { id: r.get(0)?, step: r.get(1)?, key: r.get(2)?, reason: r.get(3)? }))?
                .collect();
            rows
        })
    }

    /// The owner's decision. `Some(result)`: the effect did happen, record that result. `None`:
    /// it did not happen, free the key and let the step run again.
    pub fn resolve(&self, id: &str, applied: Option<&str>, now_ms: i64) -> Result<(), JarvisError> {
        self.store
            .write(|tx| {
                let rec: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT run_id, step, key FROM wf_reconciliations WHERE id = ?1 AND state = 'OPEN'",
                        params![id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((run, step, key)) = rec else { return Ok(Err("no such open reconciliation")) };
                if let Some(result) = applied {
                    tx.execute("UPDATE wf_effects SET status = 'DONE', result = ?3 WHERE run_id = ?1 AND key = ?2", params![run, key, result])?;
                    tx.execute("UPDATE wf_steps SET state = 'SUCCEEDED', result = ?3 WHERE run_id = ?1 AND name = ?2", params![run, step, result])?;
                } else {
                    tx.execute("DELETE FROM wf_effects WHERE run_id = ?1 AND key = ?2", params![run, key])?;
                    tx.execute("UPDATE wf_steps SET state = 'PENDING' WHERE run_id = ?1 AND name = ?2", params![run, step])?;
                }
                let label = if applied.is_some() { "applied" } else { "not-applied" };
                tx.execute(
                    "UPDATE wf_reconciliations SET state = 'RESOLVED', resolution = ?2, resolved_at = ?3 WHERE id = ?1",
                    params![id, label, now_ms],
                )?;
                let left: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM wf_reconciliations WHERE run_id = ?1 AND state = 'OPEN'",
                    params![run],
                    |r| r.get(0),
                )?;
                if left == 0 {
                    tx.execute(
                        "UPDATE wf_runs SET state = 'QUEUED', revision = revision + 1 WHERE id = ?1 AND state = 'RECONCILING'",
                        params![run],
                    )?;
                }
                Ok(Ok(()))
            })?
            .map_err(|m| err(ErrorCode::InvalidArgument, m))
    }

    /// Undo a finished effect with the caller's compensating action, only if it was declared
    /// reversible. An irreversible effect is refused: nothing is claimed to be undone.
    pub fn compensate(
        &self,
        run: &str,
        key: &str,
        undo: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), JarvisError> {
        let row: Option<(String, i64, Option<String>)> = self.store.read(|c| {
            c.query_row(
                "SELECT status, reversible, result FROM wf_effects WHERE run_id = ?1 AND key = ?2",
                params![run, key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
        })?;
        let Some((status, reversible, result)) = row else {
            return Err(err(ErrorCode::InvalidArgument, "no such effect"));
        };
        if status != "DONE" {
            return Err(err(
                ErrorCode::InvalidArgument,
                "only a finished effect can be compensated",
            ));
        }
        if reversible == 0 {
            return Err(err(
                ErrorCode::CapabilityUnavailable,
                "this effect cannot be undone",
            ));
        }
        undo(result.as_deref().unwrap_or(""))
            .map_err(|_| err(ErrorCode::CapabilityUnavailable, "compensation failed"))?;
        self.store.write(|tx| {
            tx.execute("UPDATE wf_effects SET status = 'COMPENSATED' WHERE run_id = ?1 AND key = ?2 AND status = 'DONE'", params![run, key])?;
            Ok(())
        })
    }
}

//! Coordination between agents (M5 slice S5, REQ-AGENTS-003). Agents never share memory directly:
//! evidence is shared as a reference and a hash inside a scope both hold, private context is
//! readable only by its owner, shared state changes only through proposals the core applies one at a
//! time against a revision (rejected when stale, or serialized with a merge the core runs), writes
//! and private keys are limited per agent, and outcomes are recorded by the core, once per task.

use crate::{Agent, Agents};
use jarvis_contracts::{new_uuid, ErrorCode, JarvisError};
use rusqlite::{params, OptionalExtension};

#[derive(Debug, Clone)]
pub struct Limits {
    pub max_evidence: u32,
    pub max_private_keys: u32,
    pub max_value_bytes: usize,
    /// Accepted and rejected proposals together, per agent.
    pub max_writes: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_evidence: 50,
            max_private_keys: 100,
            max_value_bytes: 64 * 1024,
            max_writes: 1000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    pub id: String,
    pub from: String,
    pub scope: String,
    pub reference: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Performance {
    pub runs: u32,
    pub passes: u32,
    /// Integer mean of the scores (0 when there are no runs).
    pub mean_score: u32,
}

pub struct Coordinator<'a> {
    agents: &'a Agents<'a>,
    limits: Limits,
}

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}
fn exhausted(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::ResourceExhausted, m)
}

fn plain(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

/// `scope/name`: the scope is one the agent holds, the name is short lowercase text.
fn split_key(key: &str) -> Option<(&str, &str)> {
    let (scope, name) = key.split_once('/')?;
    let name_ok = !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-' | b'.')
        })
        && !name.contains("..");
    (plain(scope, 64) && name_ok && key.len() <= 128).then_some((scope, name))
}

impl<'a> Coordinator<'a> {
    pub fn new(agents: &'a Agents<'a>, limits: Limits) -> Self {
        Self { agents, limits }
    }

    fn live(&self, id: &str, now: i64) -> Result<Agent, JarvisError> {
        let a = self.agents.get(id, now)?;
        if a.active {
            Ok(a)
        } else {
            Err(denied("the agent is retired"))
        }
    }

    pub fn share_evidence(
        &self,
        agent: &str,
        scope: &str,
        reference: &str,
        sha256: &str,
        now: i64,
    ) -> Result<String, JarvisError> {
        let a = self.live(agent, now)?;
        if !a.context_scope.contains(scope) {
            return Err(denied("the agent does not hold that scope"));
        }
        let hash_ok = sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit());
        if !plain(reference, 200) || !hash_ok {
            return Err(invalid("a reference and a SHA-256 hash are required"));
        }
        let id = new_uuid();
        let max = self.limits.max_evidence;
        self.agents.store().write(|tx| {
            let n: i64 = tx.query_row("SELECT COUNT(*) FROM agent_evidence WHERE agent_id = ?1", params![agent], |r| r.get(0))?;
            if n >= i64::from(max) {
                return Ok(Err(exhausted("too much evidence from this agent")));
            }
            tx.execute(
                "INSERT INTO agent_evidence(id, agent_id, scope, ref, sha256, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
                params![id, agent, scope, reference, sha256.to_ascii_lowercase(), now],
            )?;
            Ok(Ok(id.clone()))
        })?
    }

    /// Evidence in the scopes this agent holds, from agents that are still active.
    pub fn evidence_for(&self, agent: &str, now: i64) -> Result<Vec<Evidence>, JarvisError> {
        let a = self.live(agent, now)?;
        self.agents.store().read(|c| {
            let mut q = c.prepare(
                "SELECT e.id, e.agent_id, e.scope, e.ref, e.sha256 FROM agent_evidence e JOIN agents g ON g.id = e.agent_id
                 WHERE g.state = 'ACTIVE' ORDER BY e.created_at, e.id",
            )?;
            let rows = q.query_map([], |r| Ok(Evidence { id: r.get(0)?, from: r.get(1)?, scope: r.get(2)?, reference: r.get(3)?, sha256: r.get(4)? }))?;
            rows.filter(|e| e.as_ref().map_or(true, |e| a.context_scope.contains(&e.scope))).collect()
        })
    }

    pub fn put_private(
        &self,
        agent: &str,
        key: &str,
        value: &str,
        now: i64,
    ) -> Result<(), JarvisError> {
        self.live(agent, now)?;
        if !plain(key, 64) {
            return Err(invalid("invalid key"));
        }
        if value.len() > self.limits.max_value_bytes {
            return Err(exhausted("value too large"));
        }
        let max = self.limits.max_private_keys;
        self.agents.store().write(|tx| {
            let exists: Option<i64> =
                tx.query_row("SELECT 1 FROM agent_private WHERE agent_id = ?1 AND key = ?2", params![agent, key], |r| r.get(0)).optional()?;
            if exists.is_none() {
                let n: i64 = tx.query_row("SELECT COUNT(*) FROM agent_private WHERE agent_id = ?1", params![agent], |r| r.get(0))?;
                if n >= i64::from(max) {
                    return Ok(Err(exhausted("too many private keys")));
                }
            }
            tx.execute(
                "INSERT INTO agent_private(agent_id, key, value) VALUES (?1,?2,?3) ON CONFLICT(agent_id, key) DO UPDATE SET value = excluded.value",
                params![agent, key, value],
            )?;
            Ok(Ok(()))
        })?
    }

    /// Only the owner reads its private context: no other agent, parent included.
    pub fn get_private(
        &self,
        requester: &str,
        owner: &str,
        key: &str,
        now: i64,
    ) -> Result<String, JarvisError> {
        self.live(requester, now)?;
        if requester != owner {
            return Err(denied("private context belongs to its agent"));
        }
        self.agents
            .store()
            .read(|c| {
                c.query_row(
                    "SELECT value FROM agent_private WHERE agent_id = ?1 AND key = ?2",
                    params![owner, key],
                    |r| r.get(0),
                )
                .optional()
            })?
            .ok_or_else(|| invalid("no such key"))
    }

    /// Retire an agent and its descendants and wipe their private context.
    pub fn retire(&self, agent: &str) -> Result<usize, JarvisError> {
        let n = self.agents.retire(agent)?;
        self.agents.store().write(|tx| {
            tx.execute("DELETE FROM agent_private WHERE agent_id IN (SELECT id FROM agents WHERE state = 'RETIRED')", [])?;
            Ok(())
        })?;
        Ok(n)
    }

    pub fn read_shared(&self, key: &str) -> Result<Option<(String, i64)>, JarvisError> {
        self.agents.store().read(|c| {
            c.query_row(
                "SELECT value, revision FROM shared_state WHERE key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })
    }

    /// Run one proposal under the core's single writer. `decide` gets the current value and
    /// revision and returns the value to write, or a reason to reject.
    fn apply(
        &self,
        agent: &str,
        key: &str,
        value_len: usize,
        base: Option<i64>,
        now: i64,
        decide: impl FnOnce(&str, i64) -> Result<String, &'static str>,
    ) -> Result<i64, JarvisError> {
        let a = self.live(agent, now)?;
        let (scope, _) = split_key(key).ok_or_else(|| invalid("a shared key is `scope/name`"))?;
        if !a.context_scope.contains(scope) {
            return Err(denied("the agent does not hold the scope of this key"));
        }
        if value_len > self.limits.max_value_bytes {
            return Err(exhausted("value too large"));
        }
        let max = self.limits.max_writes;
        self.agents.store().write(|tx| {
            let n: i64 = tx.query_row("SELECT COUNT(*) FROM agent_proposals WHERE agent_id = ?1", params![agent], |r| r.get(0))?;
            if n >= i64::from(max) {
                return Ok(Err(exhausted("the agent's write quota is spent")));
            }
            let cur: Option<(String, i64)> =
                tx.query_row("SELECT value, revision FROM shared_state WHERE key = ?1", params![key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
            let (value, rev) = cur.clone().unwrap_or_default();
            let outcome = match base {
                Some(b) if b != rev => Err("stale revision: read the current one and propose again"),
                _ => decide(&value, rev),
            };
            match outcome {
                Ok(new) if new.len() <= self.limits.max_value_bytes => {
                    tx.execute(
                        "INSERT INTO shared_state(key, value, revision) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value = excluded.value, revision = excluded.revision",
                        params![key, new, rev + 1],
                    )?;
                    tx.execute(
                        "INSERT INTO agent_proposals(agent_id, key, base_revision, state, created_at) VALUES (?1,?2,?3,'APPLIED',?4)",
                        params![agent, key, base, now],
                    )?;
                    Ok(Ok(rev + 1))
                }
                Ok(_) => Ok(Err(exhausted("merged value too large"))),
                Err(why) => {
                    tx.execute(
                        "INSERT INTO agent_proposals(agent_id, key, base_revision, state, reason, created_at) VALUES (?1,?2,?3,'REJECTED',?4,?5)",
                        params![agent, key, base, why, now],
                    )?;
                    // The rejection is recorded, so the transaction commits; the error is returned after.
                    Ok(Err(invalid(why)))
                }
            }
        })?
    }

    /// Write only if the key is still at `expected` (0 for a key that does not exist yet).
    pub fn propose(
        &self,
        agent: &str,
        key: &str,
        expected: i64,
        value: &str,
        now: i64,
    ) -> Result<i64, JarvisError> {
        self.apply(agent, key, value.len(), Some(expected), now, |_, _| {
            Ok(value.to_string())
        })
    }

    /// Apply the proposal after whatever was written before it: the core calls `merge` with the
    /// current value and the proposed one under its single writer, so no write is lost.
    pub fn propose_serialized(
        &self,
        agent: &str,
        key: &str,
        value: &str,
        now: i64,
        merge: impl FnOnce(&str, &str) -> Option<String>,
    ) -> Result<i64, JarvisError> {
        self.apply(agent, key, value.len(), None, now, |cur, _| {
            merge(cur, value).ok_or("the proposal could not be reconciled")
        })
    }

    /// Outcomes are recorded by the core after it has judged a task, never by the agent itself.
    pub fn record_outcome(
        &self,
        task: &str,
        agent: &str,
        passed: bool,
        score: u32,
        now: i64,
    ) -> Result<(), JarvisError> {
        if !plain(task, 128) || score > 100 {
            return Err(invalid("a task id and a score of 0 to 100 are required"));
        }
        self.agents.get(agent, now).map_err(|e| {
            if e.code == ErrorCode::InvalidArgument {
                e
            } else {
                invalid("unknown or expired agent")
            }
        })?;
        self.agents.store().write(|tx| {
            let n = tx.execute(
                "INSERT OR IGNORE INTO agent_outcomes(task, agent_id, passed, score, created_at) VALUES (?1,?2,?3,?4,?5)",
                params![task, agent, passed, score, now],
            )?;
            Ok(if n == 1 { Ok(()) } else { Err(invalid("this task already has an outcome for this agent")) })
        })?
    }

    pub fn performance(&self, agent: &str) -> Result<Performance, JarvisError> {
        self.agents.store().read(|c| {
            c.query_row("SELECT COUNT(*), COALESCE(SUM(passed),0), COALESCE(SUM(score),0) FROM agent_outcomes WHERE agent_id = ?1", params![agent], |r| {
                let (runs, passes, total): (u32, u32, u32) = (r.get(0)?, r.get(1)?, r.get(2)?);
                Ok(Performance { runs, passes, mean_score: total.checked_div(runs).unwrap_or(0) })
            })
        })
    }
}

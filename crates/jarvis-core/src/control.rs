//! The owner's control surface (M8, REQ-UX-900): look at what the assistant remembers, delete it,
//! set how much it may do by itself, and stop everything. Memory and governance are the libraries
//! built in M6 and M7; this module is the thin place where the daemon calls them. Nothing here
//! runs without the owner's identity, and while safe mode is on no new task is admitted.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_governance::{Emergency, Governance, Level, Revoker};
use jarvis_memory::{Memory, Query};
use serde_json::{json, Value};
use std::time::Duration;

const OWNER: &str = "owner";

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn level_of(s: &str) -> Result<Level, JarvisError> {
    Ok(match s {
        "L0" => Level::L0,
        "L1" => Level::L1,
        "L2" => Level::L2,
        "L3" => Level::L3,
        "L4" => Level::L4,
        "L5" => Level::L5,
        _ => return Err(invalid("level is L0 to L5")),
    })
}

fn level_name(rank: i64) -> &'static str {
    ["L0", "L1", "L2", "L3", "L4", "L5"]
        .get(usize::try_from(rank).unwrap_or(0))
        .copied()
        .unwrap_or("L0")
}

/// No credential is held by the core itself yet; connectors will be listed here when they are wired.
struct NoCredentials;
impl Revoker for NoCredentials {
    fn revoke_all(&self) -> Vec<(String, bool)> {
        vec![]
    }
}

impl Core {
    /// Refuse new work while safe mode is on.
    pub(crate) fn admit(&self) -> Result<(), JarvisError> {
        Emergency::new(&self.store).admit()
    }

    /// What the owner may see of memory: a search when `query` is given, else the newest items.
    pub fn memory_view(&self, query: Option<&str>, limit: usize) -> Result<Value, JarvisError> {
        let limit = limit.clamp(1, 200);
        let mem = Memory::new(&self.store, &["user", "conversation", "tool"]);
        let now = jarvis_contracts::now_unix_ms();
        if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
            let hits = mem.search(&Query {
                requester: OWNER.into(),
                scope: None,
                text: q.into(),
                limit,
                budget: 200_000,
                now,
            })?;
            let items: Vec<Value> = hits
                .into_iter()
                .map(|h| json!({"id": h.item.id, "text": h.item.body, "type": h.item.kind.name(), "scope": h.item.scope,
                    "state": format!("{:?}", h.item.state).to_lowercase(), "sources": h.item.sources, "score": h.score}))
                .collect();
            return Ok(json!({"items": items}));
        }
        let all: Value =
            serde_json::from_str(&mem.export(OWNER)?).map_err(|_| invalid("export failed"))?;
        let mut items = all.as_array().cloned().unwrap_or_default();
        items.reverse();
        items.truncate(limit);
        Ok(json!({"items": items}))
    }

    /// Owner action: delete one memory with everything derived from it.
    pub fn memory_forget(&self, id: &str) -> Result<(), JarvisError> {
        Memory::new(&self.store, &["user"]).forget(id.trim(), OWNER)
    }

    /// The autonomy ceilings and whether safe mode is on.
    pub fn policy_view(&self) -> Result<Value, JarvisError> {
        let rows: Vec<(String, String, i64)> = self.store.read(|c| {
            let mut st =
                c.prepare("SELECT layer, subject, level FROM gov_policy ORDER BY layer, subject")?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<jarvis_store::rusqlite::Result<_>>();
            v
        })?;
        let ceilings: Vec<Value> = rows
            .into_iter()
            .map(|(l, s, v)| json!({"layer": l, "subject": s, "level": level_name(v)}))
            .collect();
        Ok(json!({"ceilings": ceilings, "safe_mode": self.admit().is_err()}))
    }

    /// Owner action: set one autonomy ceiling. An unset ceiling is the strictest (L0).
    pub fn policy_set(&self, layer: &str, subject: &str, level: &str) -> Result<(), JarvisError> {
        Governance::new(&self.store)?.set_ceiling(layer, subject, level_of(level)?, OWNER)
    }

    /// Owner action: stop admitting work, cancel what is queued or running, and record it.
    pub fn emergency_trip(&self, reason: &str) -> Result<usize, JarvisError> {
        let reason: String = reason
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        Emergency::new(&self.store).trip(
            OWNER,
            &reason,
            jarvis_contracts::now_unix_ms(),
            &[],
            &NoCredentials,
            Duration::from_millis(500),
        )?;
        // An agent that is working for the owner stops too (a request it waits on is declined).
        self.agent_stop();
        let ids: Vec<String> = self.store.read(|c| {
            let mut st =
                c.prepare("SELECT id FROM tasks WHERE state IN ('QUEUED','RUNNING') ORDER BY id")?;
            let v = st
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<jarvis_store::rusqlite::Result<_>>();
            v
        })?;
        let mut n = 0;
        for id in ids {
            if self.cancel_task(&id).is_ok() {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Owner action: leave safe mode.
    pub fn emergency_resume(&self) -> Result<(), JarvisError> {
        Emergency::new(&self.store).resume(OWNER, jarvis_contracts::now_unix_ms())
    }
}

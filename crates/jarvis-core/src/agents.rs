//! The fifteen agent profiles and the live agents (M10, "connect the engines", fourth engine).
//! This is a view: creating an agent is a separate request that the owner must approve. Each tool of a profile is shown with its catalog status
//! (implemented or planned) so the owner can see what a profile could really do today.

use crate::Core;
use jarvis_contracts::JarvisError;
use serde_json::{json, Value};

impl Core {
    pub fn agents_view(&self) -> Result<Value, JarvisError> {
        let catalog = jarvis_tools::builtin_catalog();
        let profiles: Vec<Value> = jarvis_agents::profiles()
            .into_iter()
            .map(|p| {
                let tools: Vec<Value> = p
                    .tools
                    .iter()
                    .map(|t| {
                        let status = catalog
                            .iter()
                            .find(|m| m.id == *t)
                            .map_or("unknown", |m| m.status.as_str());
                        json!({"id": t, "status": status})
                    })
                    .collect();
                json!({"name": p.name, "tools": tools, "scopes": p.scopes})
            })
            .collect();
        let now = jarvis_contracts::now_unix_ms();
        let live: Vec<Value> = self.store.read(|c| {
            c.prepare(
                "SELECT id, profile, expires_at, budget_total, budget_used FROM agents
                 WHERE state = 'ACTIVE' AND (expires_at IS NULL OR expires_at > ?1) ORDER BY created_at, id",
            )?
            .query_map([now], |r| {
                Ok(json!({"id": r.get::<_, String>(0)?, "profile": r.get::<_, String>(1)?,
                    "expires_at": r.get::<_, Option<i64>>(2)?, "budget_total": r.get::<_, i64>(3)?,
                    "budget_used": r.get::<_, i64>(4)?}))
            })?
            .collect::<Result<Vec<_>, _>>()
        })?;
        Ok(json!({
            "creation": "approval",
            "reason": "an agent is created only after you approve it, and a created agent holds permissions but runs nothing yet",
            "profiles": profiles,
            "live": live,
        }))
    }
}

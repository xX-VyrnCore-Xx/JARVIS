//! A read-only view of the fifteen agent profiles (M10, "connect the engines", fourth engine).
//! Nothing here creates an agent: creation needs an owner approval channel that is not wired, so
//! the view says so instead of offering it. Each tool of a profile is shown with its catalog status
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
        Ok(json!({
            "creation": "off",
            "reason": "creating agents needs an owner approval channel that is not connected yet",
            "profiles": profiles,
        }))
    }
}

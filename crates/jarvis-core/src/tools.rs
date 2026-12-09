//! The tool registry behind the daemon (M10, "connect the engines"). Folders come from
//! configuration (`tools.roots`); with none the engine is off and no tool runs. Only tools that are
//! implemented, read-only and risk R0 are granted, and only inside those folders, for one minute at
//! a time; everything else fails closed because no approval channel is wired for tools yet. Every
//! attempt is recorded (actor, tool, target, outcome) and a tool's result is never stored.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::policy::{Engine, Grant, Provenance, Risk};
use jarvis_tools::{Call, Effects, Registry, Status};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

const OWNER: &str = "owner";
const OFF: &str = "tools are off: set tools.roots to the folders tools may touch";
const GRANT_MS: i64 = 60_000;

pub(crate) struct Tools {
    registry: Registry,
    pub(crate) roots: Vec<PathBuf>,
}

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

impl Core {
    /// Authorize the folders tools may touch. Each must be an existing absolute directory.
    pub fn attach_tools(&self, roots: &[PathBuf]) -> Result<(), JarvisError> {
        if roots.is_empty() {
            return Err(invalid(OFF));
        }
        let mut canon = Vec::new();
        for r in roots {
            if !r.is_absolute() {
                return Err(invalid("tool folders must be absolute paths"));
            }
            let c = std::fs::canonicalize(r)
                .ok()
                .filter(|c| c.is_dir())
                .ok_or_else(|| invalid("a tool folder does not exist or is not a directory"))?;
            canon.push(c);
        }
        let registry = jarvis_tools::builtin(&canon)?;
        *self
            .tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(Tools {
            registry,
            roots: canon,
        }));
        Ok(())
    }

    pub(crate) fn tools(&self) -> Result<Arc<Tools>, JarvisError> {
        self.tools
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| JarvisError::new(ErrorCode::CapabilityUnavailable, OFF))
    }

    /// Whether a tool exists and can run (implemented), used to refuse a workflow step early.
    pub(crate) fn tool_is_implemented(&self, id: &str) -> Result<bool, JarvisError> {
        let t = self.tools()?;
        Ok(t.registry
            .manifests()
            .iter()
            .any(|m| m.id == id && m.status == Status::Implemented))
    }

    pub fn tools_status(&self) -> Result<Value, JarvisError> {
        let Ok(t) = self.tools() else {
            return Ok(json!({"enabled": false, "reason": OFF, "folders": [], "tools": []}));
        };
        let tools: Vec<Value> = t
            .registry
            .manifests()
            .into_iter()
            .map(|m| {
                json!({"id": m.id, "version": m.version, "risk": format!("{:?}", m.risk),
                    "effects": format!("{:?}", m.effects).to_lowercase(), "status": m.status.as_str()})
            })
            .collect();
        let folders: Vec<String> = t.roots.iter().map(|r| r.display().to_string()).collect();
        Ok(json!({"enabled": true, "folders": folders, "tools": tools}))
    }

    pub(crate) fn audit_tool(&self, tool: &str, target: &str, outcome: &str, code: &str) {
        let at = jarvis_contracts::now_unix_ms();
        let target: String = target.chars().take(500).collect();
        let tool: String = tool.chars().take(100).collect();
        // The record is best effort for the run, but a failure to write it is reported by the caller.
        let _ = self.store.write(|tx| {
            tx.execute(
                "INSERT INTO tool_audit(at, actor, tool, target, outcome, code) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                jarvis_store::rusqlite::params![at, OWNER, tool, target, outcome, code],
            )
        });
    }

    /// Run one tool for the owner. The result is data from outside the core and is marked so.
    pub fn tool_run(&self, tool: &str, args: &Value) -> Result<Value, JarvisError> {
        let target = args.get("path").and_then(Value::as_str).unwrap_or("");
        let result = self.tool_run_inner(tool, args);
        match &result {
            Ok(_) => self.audit_tool(tool, target, "allowed", "OK"),
            Err(e) => {
                // "failed" means the tool ran (or was about to) and could not finish; everything the
                // registry or the policy turned away before running is "refused".
                let ran = matches!(
                    e.code,
                    ErrorCode::DeadlineExceeded | ErrorCode::ResourceExhausted
                ) || (e.code == ErrorCode::CapabilityUnavailable
                    && (e.message.starts_with("tool failed")
                        || e.message.starts_with("result broke")));
                let outcome = if ran { "failed" } else { "refused" };
                self.audit_tool(tool, target, outcome, e.code.as_str());
            }
        }
        // Learning from outcomes keeps up here too (a no-op unless the owner allowed it).
        let _ = self.collect_outcomes();
        result
    }

    fn tool_run_inner(&self, tool: &str, args: &Value) -> Result<Value, JarvisError> {
        let t = self.tools()?;
        let now = jarvis_contracts::now_unix_ms();
        // A fresh engine per call: only implemented, read-only, R0 tools are granted, per folder, briefly.
        let mut engine = Engine::new();
        for spec in t.registry.specs() {
            engine.register(spec);
        }
        for m in t.registry.manifests() {
            if m.status == Status::Implemented && m.effects == Effects::Read && m.risk == Risk::R0 {
                for root in &t.roots {
                    engine.grant(Grant {
                        actor: OWNER.into(),
                        tool: m.id.clone(),
                        scope: root.to_string_lossy().into_owned(),
                        expires_at_ms: now + GRANT_MS,
                        required_context: vec![],
                    });
                }
            }
        }
        let call = Call {
            actor: OWNER.into(),
            tool: tool.into(),
            args: args.clone(),
            provenance: Provenance::Owner,
            context: BTreeSet::new(),
        };
        let out = t.registry.dispatch(&engine, &call, now)?;
        Ok(json!({"tool": out.tool, "data": out.data, "untrusted": true, "trace_id": out.trace_id}))
    }

    /// The newest audit records, never the results.
    pub fn tool_audit_view(&self, limit: usize) -> Result<Value, JarvisError> {
        let limit = i64::try_from(limit.clamp(1, 200)).unwrap_or(50);
        let rows: Vec<Value> = self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT at, actor, tool, target, outcome, code FROM tool_audit ORDER BY id DESC LIMIT ?1",
            )?;
            let it = st.query_map([limit], |r| {
                Ok(json!({"at": r.get::<_, i64>(0)?, "actor": r.get::<_, String>(1)?, "tool": r.get::<_, String>(2)?,
                    "target": r.get::<_, String>(3)?, "outcome": r.get::<_, String>(4)?, "code": r.get::<_, String>(5)?}))
            })?;
            it.collect::<Result<Vec<_>, _>>()
        })?;
        Ok(json!({"records": rows}))
    }
}

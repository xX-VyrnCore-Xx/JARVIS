//! Adapters that plug the deterministic policy engine and the OS sandbox into the core's single
//! authorization gate (REQ-ARCHITECTURE-002, REQ-SECURITY-001/003).

use crate::policy::{Decision, Executor, Policy};
use jarvis_security::policy::{Decision as EngineDecision, Engine, Provenance, Request};
use jarvis_security::sandbox::{Sandbox, Spec};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Worker proposals are decided by the policy engine. Anything that needs an approval is denied on
/// this path: approvals are an owner action (`jarvis_security::run_approved`), never a worker's.
pub struct EnginePolicy {
    engine: Arc<Engine>,
}

impl EnginePolicy {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self { engine }
    }
}

impl Policy for EnginePolicy {
    fn authorize(&self, actor: &str, tool: &str, arg: &str) -> Decision {
        self.authorize_from(actor, tool, arg, Provenance::Trusted)
    }

    fn authorize_from(&self, actor: &str, tool: &str, arg: &str, from: Provenance) -> Decision {
        let req = Request {
            actor: actor.into(),
            tool: tool.into(),
            resource: arg.into(),
            context: BTreeSet::new(),
            provenance: from,
        };
        match self.engine.decide(&req, jarvis_contracts::now_unix_ms()) {
            EngineDecision::Allow => Decision::Allow,
            EngineDecision::NeedsApproval(_) => Decision::Deny("approval required"),
            EngineDecision::Deny(why) => Decision::Deny(why),
        }
    }

    fn requires_approval(
        &self,
        actor: &str,
        tool: &str,
        arg: &str,
        from: Provenance,
    ) -> Option<String> {
        let req = Request {
            actor: actor.into(),
            tool: tool.into(),
            resource: arg.into(),
            context: BTreeSet::new(),
            provenance: from,
        };
        match self.engine.decide(&req, jarvis_contracts::now_unix_ms()) {
            EngineDecision::NeedsApproval(_) => Some(
                self.engine
                    .risk_of(tool)
                    .map_or_else(|| "R3".to_string(), |r| format!("{r:?}")),
            ),
            _ => None,
        }
    }

    fn authorize_approved(&self, actor: &str, tool: &str, arg: &str) -> Decision {
        let req = Request {
            actor: actor.into(),
            tool: tool.into(),
            resource: arg.into(),
            context: BTreeSet::new(),
            provenance: Provenance::Owner,
        };
        match self.engine.decide(&req, jarvis_contracts::now_unix_ms()) {
            EngineDecision::Allow | EngineDecision::NeedsApproval(_) => Decision::Allow,
            EngineDecision::Deny(why) => Decision::Deny(why),
        }
    }
}

/// A registered tool: a fixed executable. The proposal's argument becomes one argv entry, never a
/// shell string, so there is no unrestricted shell for agents.
#[derive(Clone)]
pub struct ExecSpec {
    pub exe: PathBuf,
    pub fixed_args: Vec<String>,
}

pub struct SandboxedExecutor {
    sandbox: Sandbox,
    tools: HashMap<String, ExecSpec>,
    scratch: PathBuf,
    outputs: Mutex<Vec<String>>,
}

impl SandboxedExecutor {
    pub fn new(sandbox: Sandbox, tools: HashMap<String, ExecSpec>, scratch: PathBuf) -> Self {
        Self {
            sandbox,
            tools,
            scratch,
            outputs: Mutex::new(Vec::new()),
        }
    }

    /// Standard output of every successful run, in order (for audit and tests).
    pub fn outputs(&self) -> Vec<String> {
        self.outputs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl Executor for SandboxedExecutor {
    fn execute(&self, tool: &str, arg: &str) -> Result<String, String> {
        let spec = self.tools.get(tool).ok_or("tool is not registered")?;
        let mut args = spec.fixed_args.clone();
        args.push(arg.to_string());
        let out = self
            .sandbox
            .run(&Spec {
                exe: spec.exe.clone(),
                args,
                scratch: self.scratch.clone(),
                read_only: vec![],
                extra_exec: vec![],
                timeout: Duration::from_secs(5),
            })
            .map_err(|e| e.message)?;
        if out.status == Some(0) {
            self.outputs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(out.stdout.clone());
            Ok(out.stdout)
        } else {
            Err("sandboxed tool failed".into())
        }
    }
}

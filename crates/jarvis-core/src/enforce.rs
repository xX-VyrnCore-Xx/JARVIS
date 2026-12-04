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
    /// Directories the program may read (nothing else is readable but the scratch directory).
    pub read_only: Vec<PathBuf>,
    /// Other programs it may start, such as the interpreter of a script.
    pub extra_exec: Vec<PathBuf>,
}

impl ExecSpec {
    pub fn new(exe: PathBuf, fixed_args: Vec<String>) -> Self {
        Self {
            exe,
            fixed_args,
            read_only: vec![],
            extra_exec: vec![],
        }
    }
}

/// One sandboxed tool for every capability of every active plugin. The plugin's directory is the
/// only extra thing it may read. A binary entry is run directly; a script (`#!` line) is run by its
/// interpreter, which must be a program the sandbox can start on its own (on macOS `/bin/sh` is a
/// selector that needs more access than the sandbox grants, so a script plugin names `/bin/bash`
/// or another real interpreter; one that cannot start fails closed). The capability name is the
/// entry's first argument and the proposal's argument its second.
pub fn plugin_tools(reg: &jarvis_security::plugin::PluginRegistry) -> HashMap<String, ExecSpec> {
    let mut out = HashMap::new();
    for c in reg.active() {
        let entry = c.entry_path();
        let interpreter = std::fs::read_to_string(&entry)
            .ok()
            .and_then(|t| t.strip_prefix("#!").map(str::to_string))
            .and_then(|t| {
                t.lines()
                    .next()
                    .and_then(|l| l.split_whitespace().next().map(PathBuf::from))
            });
        for k in &c.manifest.capabilities {
            let (exe, mut fixed_args) = match &interpreter {
                Some(i) => (i.clone(), vec![entry.to_string_lossy().into_owned()]),
                None => (entry.clone(), vec![]),
            };
            fixed_args.push(k.name.clone());
            out.insert(
                k.name.clone(),
                ExecSpec {
                    exe,
                    fixed_args,
                    read_only: vec![c.root.clone()],
                    extra_exec: vec![],
                },
            );
        }
    }
    out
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
                read_only: spec.read_only.clone(),
                extra_exec: spec.extra_exec.clone(),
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

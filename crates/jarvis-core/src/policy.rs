//! The single authorization interface through which privileged tools run (REQ-ARCHITECTURE-002).
//! Workers only *propose*; the core decides deterministically (default deny) and executes.

use jarvis_contracts::{ErrorCode, JarvisError};
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(&'static str),
}

pub trait Policy: Send + Sync {
    fn authorize(&self, actor: &str, tool: &str, arg: &str) -> Decision;
}

pub trait Executor: Send + Sync {
    fn execute(&self, tool: &str, arg: &str) -> Result<String, String>;
}

/// Default: nothing is permitted.
pub struct DenyAll;

impl Policy for DenyAll {
    fn authorize(&self, _: &str, _: &str, _: &str) -> Decision {
        Decision::Deny("default deny")
    }
}

/// Allow exactly the named tools.
pub struct AllowList(pub Vec<String>);

impl Policy for AllowList {
    fn authorize(&self, _: &str, tool: &str, _: &str) -> Decision {
        if self.0.iter().any(|t| t == tool) {
            Decision::Allow
        } else {
            Decision::Deny("tool not in allow list")
        }
    }
}

pub struct NullExecutor;

impl Executor for NullExecutor {
    fn execute(&self, _: &str, _: &str) -> Result<String, String> {
        Err("no executor configured".into())
    }
}

#[derive(Clone)]
pub struct Gate {
    policy: Arc<dyn Policy>,
    executor: Arc<dyn Executor>,
}

impl Default for Gate {
    fn default() -> Self {
        Self {
            policy: Arc::new(DenyAll),
            executor: Arc::new(NullExecutor),
        }
    }
}

impl Gate {
    pub fn new(policy: Arc<dyn Policy>, executor: Arc<dyn Executor>) -> Self {
        Self { policy, executor }
    }

    /// Policy decision only (no side effects).
    pub fn authorize(&self, actor: &str, tool: &str, arg: &str) -> Result<(), JarvisError> {
        match self.policy.authorize(actor, tool, arg) {
            Decision::Allow => Ok(()),
            Decision::Deny(why) => Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                format!("{tool} denied: {why}"),
            )),
        }
    }

    /// Execute an already authorized tool. Callers record intent before and the result after.
    pub fn execute(&self, tool: &str, arg: &str) -> Result<String, JarvisError> {
        self.executor.execute(tool, arg).map_err(|_| {
            JarvisError::new(ErrorCode::CapabilityUnavailable, "tool execution failed")
        })
    }

    /// Authorize, then execute (for callers that do not need intent/result bookkeeping).
    pub fn run(&self, actor: &str, tool: &str, arg: &str) -> Result<String, JarvisError> {
        self.authorize(actor, tool, arg)?;
        self.execute(tool, arg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Rec(Mutex<Vec<String>>);
    impl Executor for Rec {
        fn execute(&self, tool: &str, _: &str) -> Result<String, String> {
            self.0.lock().unwrap().push(tool.into());
            Ok("ran".into())
        }
    }

    #[test]
    fn default_gate_denies_and_never_executes() {
        let rec = Arc::new(Rec(Mutex::new(vec![])));
        let g = Gate::new(Arc::new(DenyAll), rec.clone());
        assert_eq!(
            g.run("worker", "tool.delete_files", "/").unwrap_err().code,
            ErrorCode::PermissionDenied
        );
        assert!(rec.0.lock().unwrap().is_empty());
    }

    #[test]
    fn allow_list_is_exact() {
        let rec = Arc::new(Rec(Mutex::new(vec![])));
        let g = Gate::new(Arc::new(AllowList(vec!["tool.echo".into()])), rec.clone());
        assert_eq!(g.run("worker", "tool.echo", "x").unwrap(), "ran");
        assert!(g.run("worker", "tool.echo2", "x").is_err());
        assert_eq!(rec.0.lock().unwrap().as_slice(), ["tool.echo"]);
    }
}

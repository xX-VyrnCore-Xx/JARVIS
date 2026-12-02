//! The single authorization interface through which privileged tools run (REQ-ARCHITECTURE-002).
//! Workers only *propose*; the core decides deterministically (default deny) and executes.

use jarvis_contracts::{ErrorCode, JarvisError};
pub use jarvis_security::policy::Provenance;
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Deny(&'static str),
}

pub trait Policy: Send + Sync {
    fn authorize(&self, actor: &str, tool: &str, arg: &str) -> Decision;

    /// Authorization when the origin of the action is known. Anything derived from retrieved or
    /// generated content (`Untrusted`) is denied unless an implementation explicitly decides
    /// otherwise: content can never grant itself permission. The default is safe by construction.
    /// The risk label when the action is allowed only with the owner's explicit approval, so the core
    /// can put a pending approval in front of the owner instead of silently denying.
    fn requires_approval(&self, _: &str, _: &str, _: &str, _: Provenance) -> Option<String> {
        None
    }

    /// Decision for an action the owner has approved. Approval stands in for a required step-up and
    /// for nothing else: unknown tools, missing grants and critical risk stay denied. The default
    /// refuses, so a policy that does not opt in can never be overridden by an approval.
    fn authorize_approved(&self, _: &str, _: &str, _: &str) -> Decision {
        Decision::Deny("approval cannot override this policy")
    }

    fn authorize_from(&self, actor: &str, tool: &str, arg: &str, from: Provenance) -> Decision {
        match from {
            Provenance::Untrusted => Decision::Deny("untrusted content cannot authorize an action"),
            Provenance::Owner | Provenance::Trusted => self.authorize(actor, tool, arg),
        }
    }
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
        Self::verdict(tool, self.policy.authorize(actor, tool, arg))
    }

    /// Policy decision for an action whose origin is known (see [`Policy::authorize_from`]).
    pub fn authorize_from(
        &self,
        actor: &str,
        tool: &str,
        arg: &str,
        from: Provenance,
    ) -> Result<(), JarvisError> {
        Self::verdict(tool, self.policy.authorize_from(actor, tool, arg, from))
    }

    fn verdict(tool: &str, d: Decision) -> Result<(), JarvisError> {
        match d {
            Decision::Allow => Ok(()),
            Decision::Deny(why) => Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                format!("{tool} denied: {why}"),
            )),
        }
    }

    pub fn requires_approval(
        &self,
        actor: &str,
        tool: &str,
        arg: &str,
        from: Provenance,
    ) -> Option<String> {
        self.policy.requires_approval(actor, tool, arg, from)
    }

    /// Whether an approval could stand in for what this action needs, without running anything.
    pub fn check_approved(&self, actor: &str, tool: &str, arg: &str) -> Result<(), JarvisError> {
        Self::verdict(tool, self.policy.authorize_approved(actor, tool, arg))
    }

    /// Execute an action the owner approved, if the policy allows an approval to stand in for it.
    pub fn execute_approved(
        &self,
        actor: &str,
        tool: &str,
        arg: &str,
    ) -> Result<String, JarvisError> {
        Self::verdict(tool, self.policy.authorize_approved(actor, tool, arg))?;
        self.execute(tool, arg)
    }

    /// Authorize with provenance, then execute.
    pub fn run_from(
        &self,
        actor: &str,
        tool: &str,
        arg: &str,
        from: Provenance,
    ) -> Result<String, JarvisError> {
        self.authorize_from(actor, tool, arg, from)?;
        self.execute(tool, arg)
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
    fn untrusted_content_is_denied_by_default_even_for_an_allowed_tool() {
        let rec = Arc::new(Rec(Mutex::new(vec![])));
        let g = Gate::new(Arc::new(AllowList(vec!["tool.echo".into()])), rec.clone());
        for from in [Provenance::Owner, Provenance::Trusted] {
            assert_eq!(g.run_from("a", "tool.echo", "x", from).unwrap(), "ran");
        }
        let e = g
            .run_from("a", "tool.echo", "x", Provenance::Untrusted)
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied);
        assert_eq!(
            rec.0.lock().unwrap().len(),
            2,
            "the untrusted request never executed"
        );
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

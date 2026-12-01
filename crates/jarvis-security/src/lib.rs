//! Deterministic security enforcement (M1 slice S6): policy engine, single-use approvals bound to
//! the exact action, OS sandbox for untrusted execution, and plugin manifest validation.
//! Nothing here consults a model: decisions depend only on structured fields (ADR-005).

pub mod action;
pub mod approval;
pub mod plugin;
pub mod policy;
pub mod provenance;
pub mod sandbox;

pub use action::CanonicalAction;

use approval::Approvals;
use jarvis_contracts::{ErrorCode, JarvisError};
use policy::{Decision, Engine, Request};

/// The owner-driven execution path: decide, require and consume an exact approval when the
/// policy asks for one, and only then run `exec`. Anything but an explicit allow never reaches it.
pub fn run_approved(
    engine: &Engine,
    approvals: &Approvals<'_>,
    req: &Request,
    action: &CanonicalAction,
    approval: Option<(&str, &str)>,
    now_ms: i64,
    exec: impl FnOnce() -> Result<String, String>,
) -> Result<String, JarvisError> {
    if req.actor != action.actor || req.tool != action.tool || req.resource != action.target {
        return Err(JarvisError::new(
            ErrorCode::InvalidArgument,
            "request and approved action differ",
        ));
    }
    match engine.decide(req, now_ms) {
        Decision::Deny(why) => return Err(JarvisError::new(ErrorCode::PermissionDenied, why)),
        Decision::Allow => {}
        Decision::NeedsApproval(_) => {
            let Some((id, nonce)) = approval else {
                return Err(JarvisError::new(
                    ErrorCode::PermissionDenied,
                    "approval required",
                ));
            };
            approvals.consume(id, nonce, action, now_ms)?;
        }
    }
    exec().map_err(|_| JarvisError::new(ErrorCode::CapabilityUnavailable, "execution failed"))
}

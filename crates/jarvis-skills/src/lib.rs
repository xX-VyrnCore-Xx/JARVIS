//! Tool quarantine and skills (M5 slice S6, REQ-TOOLS-SKILLS-003). A new tool is only a candidate:
//! it joins a registry once the owner approves it, and the owner can approve only when someone other
//! than the proposer reviewed it and a test passed, both against the exact source in question.
//! Skills are immutable versioned recipes over catalog tools; a skill, including one learned from an
//! opt-in demonstration, is never active without a passing test and the owner's approval.

mod quarantine;
mod skills;

pub use quarantine::{Quarantine, State};
pub use skills::{Demo, Demonstration, PlannedStep, SkillRow, Skills};

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use rusqlite::Transaction;

/// The only identity that may approve or reject.
pub const OWNER: &str = "owner";

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

/// Run `f` in one write transaction; its inner error is returned after the commit, so a
/// rejection never leaves a half-applied change and is never mistaken for a database fault.
fn tx<T>(
    store: &Store,
    f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<Result<T, JarvisError>>,
) -> Result<T, JarvisError> {
    store.write(f)?
}

fn plain(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

fn sha_ok(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

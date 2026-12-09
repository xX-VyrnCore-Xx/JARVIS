//! Approvals as the owner meets them (REQ-UX-003, REQ-SECURITY-002): a pending request shows exactly
//! the tool, target, parameters, risk, summary and expiry of the action that will run, and the owner's
//! decision either runs that action once or refuses it. The binding to the action hash, the single use
//! and the expiry are enforced by `jarvis_security::approval`; this module connects them to the core:
//! the policy asks for an approval, the owner decides over IPC, the core executes.

use crate::policy::Gate;
use crate::recovery::{Notice, Notifier};
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::action::CanonicalAction;
use jarvis_security::approval::{Approvals, Context, Pending};
use jarvis_store::events::publish_in;
use jarvis_store::Store;
use sha2::{Digest, Sha256};

/// How long the owner has to decide.
pub const TTL_MS: i64 = 15 * 60_000;

pub struct Ask<'a> {
    pub actor: &'a str,
    pub tool: &'a str,
    pub target: &'a str,
    pub risk: &'a str,
    pub summary: &'a str,
    pub task_id: Option<&'a str>,
}

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn short_ok(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && !s.chars().any(char::is_control)
}

/// Put an action in front of the owner. The same pending action is not asked twice. Anything that
/// looks like a secret is refused rather than stored and displayed.
pub fn request(
    store: &Store,
    notifier: &dyn Notifier,
    restricted: &dyn Fn(&str) -> bool,
    a: &Ask<'_>,
) -> Result<String, JarvisError> {
    // Names starting with `core.` are actions the core itself performs (pairing a device, creating an
    // agent). Only the core's own code may ask for them, never a worker or a caller of this function.
    if a.tool.starts_with(CORE_PREFIX) {
        return Err(bad("that action can only be requested by the core itself"));
    }
    request_inner(store, notifier, restricted, a)
}

/// The tool-name prefix of actions the core performs itself after the owner approves.
pub(crate) const CORE_PREFIX: &str = "core.";

pub(crate) fn request_core(
    store: &Store,
    notifier: &dyn Notifier,
    restricted: &dyn Fn(&str) -> bool,
    a: &Ask<'_>,
) -> Result<String, JarvisError> {
    if !a.tool.starts_with(CORE_PREFIX) {
        return Err(bad("not a core action"));
    }
    request_inner(store, notifier, restricted, a)
}

fn request_inner(
    store: &Store,
    notifier: &dyn Notifier,
    restricted: &dyn Fn(&str) -> bool,
    a: &Ask<'_>,
) -> Result<String, JarvisError> {
    if !short_ok(a.tool, 128)
        || !short_ok(a.target, 1024)
        || !short_ok(a.summary, 300)
        || a.risk.len() > 8
    {
        return Err(bad(
            "approval request has an empty, oversized or control-character field",
        ));
    }
    if [a.tool, a.target, a.summary].iter().any(|t| restricted(t)) {
        return Err(bad("approval request contains secret material"));
    }
    let action = CanonicalAction::new(a.actor, a.tool, a.target, &[]);
    let now = jarvis_contracts::now_unix_ms();
    let before = Approvals(store).pending(now)?.len();
    let id = Approvals(store).request_with(
        &action,
        TTL_MS,
        now,
        &Context {
            risk: a.risk.into(),
            summary: a.summary.into(),
            task_id: a.task_id.map(Into::into),
        },
    )?;
    if Approvals(store).pending(now)?.len() > before {
        let _ = notifier.notice(&Notice {
            kind: "approval".into(),
            text: format!("Approval needed: {} ({})", a.tool, a.risk),
        });
    }
    Ok(id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decided {
    Denied,
    /// Granted and run; `output_len` is the size of what the tool printed (the output itself is not
    /// stored in the log).
    Executed {
        output_len: usize,
    },
    /// Granted (and consumed) but the tool failed; it may or may not have had an effect.
    Failed,
}

fn sha8(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn record_effect(store: &Store, p: &Pending, status: &str, result: &str, now: i64) {
    let Some(task) = &p.task_id else { return };
    let hash: String = Sha256::digest(p.target.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let _ = store.write(|tx| {
        let n = tx.execute(
            "UPDATE effect_log SET status=?4, result_hash=?5, completed_at=?6 WHERE task_id=?1 AND tool=?2 AND arg_hash=?3",
            (task, &p.tool, &hash, status, result, now),
        )?;
        if n == 0 {
            tx.execute(
                "INSERT INTO effect_log(id, task_id, tool, arg_hash, status, result_hash, created_at, completed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                (jarvis_contracts::new_uuid(), task, &p.tool, &hash, status, result, now),
            )?;
        }
        Ok(())
    });
}

impl Core {
    /// Ask the owner to approve an action (used by tests and by callers other than the worker path).
    pub fn request_approval(&self, a: &Ask<'_>) -> Result<String, JarvisError> {
        request(
            &self.store,
            self.notifier.as_ref(),
            &|t| self.is_restricted(t),
            a,
        )
    }

    pub fn pending_approvals(&self) -> Result<Vec<Pending>, JarvisError> {
        Approvals(&self.store).pending(jarvis_contracts::now_unix_ms())
    }

    /// The owner's decision. Granting runs the stored action exactly once through the gate; nothing
    /// the caller sends can change what runs, because only the approval id is accepted and the action
    /// is rebuilt from the stored row and checked against the hash that was shown.
    pub fn decide_approval(&self, id: &str, grant: bool) -> Result<Decided, JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        let ap = Approvals(&self.store);
        let p = ap.get(id)?.ok_or_else(|| bad("unknown approval"))?;
        if p.state != "PENDING" {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "approval was already decided",
            ));
        }
        if !grant {
            ap.deny(id, now)?;
            if p.tool.starts_with(crate::files::PREFIX) {
                self.fs_cleanup(&p);
            }
            self.store
                .write(|tx| publish_in(tx, id, "approval.denied", p.tool.as_bytes()).map(|_| ()))?;
            return Ok(Decided::Denied);
        }
        let action = Approvals::action_of(&p)?;
        if p.tool.starts_with(CORE_PREFIX) {
            // An action the core performs itself: the same single use, expiry and hash binding, then
            // the core re-checks every limit before it acts. The tool gate does not apply to it.
            let nonce = ap.grant(id, now)?;
            ap.consume(id, &nonce, &action, now)?;
            return self.run_core_action(&p, now);
        }
        // Policy first: an approval never covers what the policy forbids, and a refused action must
        // not spend the approval.
        self.gate.check_approved(&p.actor, &p.tool, &p.target)?;
        let nonce = ap.grant(id, now)?;
        ap.consume(id, &nonce, &action, now)?;
        run_approved(&self.store, &self.gate, &p, now)
    }
}

fn run_approved(store: &Store, gate: &Gate, p: &Pending, now: i64) -> Result<Decided, JarvisError> {
    if p.task_id.is_some() {
        record_effect(store, p, "INTENT", "", now);
    }
    match gate.execute_approved(&p.actor, &p.tool, &p.target) {
        Ok(out) => {
            record_effect(store, p, "DONE", &sha8(&out), now);
            store.write(|tx| {
                publish_in(
                    tx,
                    &p.id,
                    "approval.executed",
                    format!("{}:{}", p.tool, out.len()).as_bytes(),
                )
                .map(|_| ())
            })?;
            Ok(Decided::Executed {
                output_len: out.len(),
            })
        }
        Err(_) => {
            // The approval is spent either way; the intent stays recorded, as for any failed effect.
            store.write(|tx| {
                publish_in(tx, &p.id, "approval.failed", p.tool.as_bytes()).map(|_| ())
            })?;
            Ok(Decided::Failed)
        }
    }
}

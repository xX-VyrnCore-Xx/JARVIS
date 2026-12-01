//! REQ-SECURITY-001/002: privileged actions run only through decide -> exact approval -> execute.

use jarvis_contracts::ErrorCode;
use jarvis_security::approval::Approvals;
use jarvis_security::policy::{Engine, Grant, Provenance, Request, Risk, ToolSpec};
use jarvis_security::{run_approved, CanonicalAction};
use jarvis_store::Store;
use std::cell::Cell;
use std::collections::BTreeSet;

fn engine() -> Engine {
    let mut e = Engine::new();
    for (n, r) in [
        ("tool.read", Risk::R1),
        ("tool.delete", Risk::R3),
        ("tool.wipe", Risk::R4),
    ] {
        e.register(ToolSpec {
            name: n.into(),
            risk: r,
        });
        e.grant(Grant {
            actor: "owner".into(),
            tool: n.into(),
            scope: "/data".into(),
            expires_at_ms: 1_000_000,
            required_context: vec![],
        });
    }
    e
}

fn store(tag: &str) -> Store {
    let d = std::env::temp_dir().join(format!("japp-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("jarvis.db")).unwrap()
}

fn req(tool: &str, res: &str, p: Provenance) -> Request {
    Request {
        actor: "owner".into(),
        tool: tool.into(),
        resource: res.into(),
        context: BTreeSet::new(),
        provenance: p,
    }
}

#[test]
fn test_security_002_privileged_action_needs_the_exact_approval_and_runs_once() {
    let (e, s) = (engine(), store("exact"));
    let ap = Approvals(&s);
    let runs = Cell::new(0);
    let exec = || {
        runs.set(runs.get() + 1);
        Ok("deleted".to_string())
    };
    let r = req("tool.delete", "/data/a", Provenance::Owner);
    let action = CanonicalAction::new("owner", "tool.delete", "/data/a", &[]);
    // No approval: refused, nothing ran.
    assert_eq!(
        run_approved(&e, &ap, &r, &action, None, 10, exec)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(runs.get(), 0);
    let id = ap.request(&action, 60_000, 10).unwrap();
    let nonce = ap.grant(&id, 11).unwrap();
    // Approval for a different target does not authorise this request even though the policy allows both.
    let other = CanonicalAction::new("owner", "tool.delete", "/data/b", &[]);
    let r_other = req("tool.delete", "/data/b", Provenance::Owner);
    assert!(run_approved(&e, &ap, &r_other, &other, Some((&id, &nonce)), 12, exec).is_err());
    assert_eq!(runs.get(), 0);
    // Request/action mismatch is refused outright.
    assert_eq!(
        run_approved(&e, &ap, &r, &other, Some((&id, &nonce)), 12, exec)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    // The exact action runs once; the replay does not.
    assert_eq!(
        run_approved(&e, &ap, &r, &action, Some((&id, &nonce)), 12, exec).unwrap(),
        "deleted"
    );
    assert_eq!(runs.get(), 1);
    assert!(run_approved(&e, &ap, &r, &action, Some((&id, &nonce)), 13, exec).is_err());
    assert_eq!(runs.get(), 1, "replayed approval must not execute again");
}

#[test]
fn critical_risk_and_untrusted_content_never_run_on_policy_alone() {
    let (e, s) = (engine(), store("crit"));
    let ap = Approvals(&s);
    let runs = Cell::new(0);
    let exec = || {
        runs.set(runs.get() + 1);
        Ok(String::new())
    };
    // R4 is denied even with a valid approval.
    let wipe = CanonicalAction::new("owner", "tool.wipe", "/data/a", &[]);
    let id = ap.request(&wipe, 60_000, 10).unwrap();
    let nonce = ap.grant(&id, 11).unwrap();
    let r = req("tool.wipe", "/data/a", Provenance::Owner);
    assert!(run_approved(&e, &ap, &r, &wipe, Some((&id, &nonce)), 12, exec).is_err());
    // Untrusted provenance on a low-risk tool needs an approval too.
    let read = CanonicalAction::new("owner", "tool.read", "/data/a", &[]);
    let r = req("tool.read", "/data/a", Provenance::Untrusted);
    assert_eq!(
        run_approved(&e, &ap, &r, &read, None, 12, exec)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    // Trusted provenance with a grant runs without one.
    let r = req("tool.read", "/data/a", Provenance::Trusted);
    assert!(run_approved(&e, &ap, &r, &read, None, 12, exec).is_ok());
    assert_eq!(runs.get(), 1);
    // Out of scope is denied regardless of approvals.
    let far = CanonicalAction::new("owner", "tool.read", "/etc/passwd", &[]);
    assert!(run_approved(
        &e,
        &ap,
        &req("tool.read", "/etc/passwd", Provenance::Owner),
        &far,
        None,
        12,
        exec
    )
    .is_err());
    assert_eq!(runs.get(), 1);
}

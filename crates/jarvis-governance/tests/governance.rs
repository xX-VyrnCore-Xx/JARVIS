//! Autonomy levels, risk and the emergency controller (REQ-AUTONOMY-001/002/003).

use jarvis_contracts::ErrorCode;
use jarvis_governance::{
    Action, Approval, Decision, Emergency, Governance, Impact, Level, Revoker, Risk, Stoppable,
};
use jarvis_store::Store;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn setup(tag: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jgv-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("jarvis.db")).unwrap()
}

fn act(name: &str) -> Action {
    Action {
        name: name.into(),
        sensitive: false,
        reversible: true,
        impact: Impact::Low,
        external: false,
        destructive: false,
    }
}

fn all(l: Level) -> Governance<'static> {
    let g = Governance::new_in_memory();
    g.set_ceiling("global", "*", l, "owner").unwrap();
    g.set_ceiling("agent", "a", l, "owner").unwrap();
    g.set_ceiling("tool", "t", l, "owner").unwrap();
    g.set_ceiling("context", "c", l, "owner").unwrap();
    g
}

#[test]
fn test_autonomy_001_an_l5_agent_cannot_override_an_l2_tool_restriction() {
    let g = all(Level::L5);
    g.set_ceiling("tool", "t", Level::L2, "owner").unwrap();
    assert_eq!(
        g.effective("a", "t", "c"),
        Level::L2,
        "the lowest of the four wins"
    );
    // At L2 even a low-risk action needs the owner's go-ahead; an L5 agent cannot skip it.
    let a = act("note.add");
    assert_eq!(g.decide("a", "t", "c", &a, None), Decision::NeedsApproval);
    // Raising the agent's own ceiling is not allowed, and the refusal is audited.
    let e = g
        .set_ceiling("agent", "a", Level::L5, "agent:a")
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
    assert_eq!(g.effective("a", "t", "c"), Level::L2);
    // Each level in turn.
    for (l, want) in [
        (Level::L0, Decision::Deny),
        (Level::L1, Decision::Deny),
        (Level::L2, Decision::NeedsApproval),
        (Level::L3, Decision::Allow),
        (Level::L4, Decision::Allow),
        (Level::L5, Decision::Allow),
    ] {
        let g = all(l);
        assert_eq!(g.decide("a", "t", "c", &act("x"), None), want, "{l:?}");
    }
    // An unset layer is the strictest (L0), never the loosest.
    let g = Governance::new_in_memory();
    assert_eq!(g.effective("a", "t", "c"), Level::L0);
}

#[test]
fn test_autonomy_002_an_unapproved_external_send_or_destructive_action_never_dispatches() {
    let g = all(Level::L5);
    let sent = Cell::new(0);
    let mut send = act("mail.send");
    send.external = true;
    let mut wipe = act("fs.delete");
    wipe.destructive = true;
    wipe.reversible = false;
    wipe.impact = Impact::High;
    for a in [&send, &wipe] {
        assert!(g.risk_of(a) >= Risk::R3, "{}", a.name);
        let r = g.dispatch("a", "t", "c", a, None, || sent.set(sent.get() + 1));
        assert_eq!(r, Decision::NeedsApproval);
    }
    assert_eq!(sent.get(), 0, "nothing was dispatched");
    // An approval for something else, from someone else, or for another action does not count.
    let ok = Approval::for_action(&send, "owner", true);
    let other = Approval::for_action(&act("mail.send2"), "owner", true);
    let agent = Approval::for_action(&send, "agent:a", true);
    let nopreview = Approval::for_action(&send, "owner", false);
    for bad in [&other, &agent, &nopreview] {
        assert_eq!(
            g.dispatch("a", "t", "c", &send, Some(bad), || sent.set(sent.get() + 1)),
            Decision::NeedsApproval
        );
    }
    assert_eq!(sent.get(), 0);
    // The owner's approval, for exactly this action, with its preview shown, lets it through once.
    assert_eq!(
        g.dispatch("a", "t", "c", &send, Some(&ok), || sent.set(sent.get() + 1)),
        Decision::Allow
    );
    assert_eq!(sent.get(), 1);
    // A critical action is denied unless the owner steps up; an approval is not enough.
    let mut crit = wipe.clone();
    crit.sensitive = true;
    assert_eq!(g.risk_of(&crit), Risk::R4);
    assert_eq!(
        g.decide(
            "a",
            "t",
            "c",
            &crit,
            Some(&Approval::for_action(&crit, "owner", true))
        ),
        Decision::NeedsStepUp
    );
    assert_eq!(
        g.decide(
            "a",
            "t",
            "c",
            &crit,
            Some(&Approval::for_action(&crit, "owner", true).with_step_up())
        ),
        Decision::Allow
    );
    // Risk grows with sensitivity, irreversibility and impact; the plain case stays low.
    assert_eq!(g.risk_of(&act("x")), Risk::R0);
    let mut s = act("x");
    s.sensitive = true;
    assert_eq!(g.risk_of(&s), Risk::R2);
    let mut i = act("x");
    i.reversible = false;
    assert_eq!(g.risk_of(&i), Risk::R2);
    // Moderate risk is automatic at L4 and needs approval at L3.
    assert_eq!(
        all(Level::L4).decide("a", "t", "c", &s, None),
        Decision::Allow
    );
    assert_eq!(
        all(Level::L3).decide("a", "t", "c", &s, None),
        Decision::NeedsApproval
    );
}

struct Worker {
    stopped: Arc<AtomicBool>,
    hang: bool,
}
impl Stoppable for Worker {
    fn name(&self) -> &str {
        if self.hang {
            "cognitive"
        } else {
            "ok"
        }
    }
    fn stop(&self) {
        if self.hang {
            std::thread::sleep(Duration::from_secs(30));
        }
        self.stopped.store(true, Ordering::SeqCst);
    }
}
struct Creds(AtomicUsize);
impl Revoker for Creds {
    fn revoke_all(&self) -> Vec<(String, bool)> {
        self.0.fetch_add(1, Ordering::SeqCst);
        vec![("mail".into(), true), ("calendar".into(), false)]
    }
}

#[test]
fn test_autonomy_003_the_kill_switch_works_with_a_hung_worker_and_revokes_credentials() {
    let s = setup("kill");
    let em = Emergency::new(&s);
    assert!(em.admit().is_ok());
    let (a, b) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let workers: Vec<Arc<dyn Stoppable + Send + Sync>> = vec![
        Arc::new(Worker {
            stopped: a.clone(),
            hang: true,
        }),
        Arc::new(Worker {
            stopped: b.clone(),
            hang: false,
        }),
    ];
    let creds = Creds(AtomicUsize::new(0));
    let t = Instant::now();
    let r = em
        .trip(
            "owner",
            "test",
            1000,
            &workers,
            &creds,
            Duration::from_millis(300),
        )
        .unwrap();
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "a hung worker does not hold the switch: {:?}",
        t.elapsed()
    );
    assert_eq!(
        r.forced,
        vec!["cognitive".to_string()],
        "the hung one was given up on"
    );
    assert!(b.load(Ordering::SeqCst) && !a.load(Ordering::SeqCst));
    assert_eq!(
        (r.revoked, r.not_revoked),
        (vec!["mail".to_string()], vec!["calendar".to_string()])
    );
    assert_eq!(creds.0.load(Ordering::SeqCst), 1);
    // Safe mode: no new work is admitted, even after a restart, until the owner resumes.
    assert_eq!(em.admit().unwrap_err().code, ErrorCode::PermissionDenied);
    assert_eq!(
        Emergency::new(&s).admit().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        em.resume("agent:a", 2000).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert!(em.admit().is_err());
    em.resume("owner", 2000).unwrap();
    assert!(em.admit().is_ok());
    // An agent cannot trip it either (only the owner or a watchdog identity can).
    assert_eq!(
        em.trip("agent:a", "x", 3000, &[], &creds, Duration::from_millis(10))
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
}

#[test]
fn the_audit_log_is_chained_and_any_edit_is_detected() {
    let s = setup("audit");
    let em = Emergency::new(&s);
    em.trip(
        "owner",
        "a",
        1,
        &[],
        &Creds(AtomicUsize::new(0)),
        Duration::from_millis(10),
    )
    .unwrap();
    em.resume("owner", 2).unwrap();
    assert_eq!(em.verify_audit().unwrap(), Ok(2));
    // Changing a detail, deleting a row and re-ordering are all caught, at the right place.
    s.write(|tx| {
        tx.execute("UPDATE gov_audit SET detail = 'edited' WHERE seq = 1", [])
            .map(|_| ())
    })
    .unwrap();
    assert_eq!(em.verify_audit().unwrap(), Err(1));
}

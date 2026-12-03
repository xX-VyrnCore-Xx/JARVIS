//! Effects, idempotency and reconciliation (REQ-WORKFLOW-002, TEST-WORKFLOW-002).

use jarvis_contracts::ErrorCode;
use jarvis_store::Store;
use jarvis_workflow::{
    EffectSpec, Effector, Engine, Outcome, RunState, Spec, StepRunner, StepSpec,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

fn db(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jfx-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("jarvis.db")
}

fn one_step(e: &Engine) -> String {
    e.create(
        &Spec {
            priority: 0,
            deadline_ms: 1_000_000,
            steps: vec![StepSpec {
                name: "pay".into(),
                deps: vec![],
                priority: 0,
                max_attempts: 3,
                when: None,
            }],
        },
        0,
    )
    .unwrap()
}

/// A remote system: counts dispatches and answers from a script (the last answer repeats).
struct Remote {
    calls: AtomicUsize,
    script: Mutex<Vec<Outcome>>,
    seen_keys: Mutex<Vec<String>>,
}
impl Remote {
    fn new(script: Vec<Outcome>) -> Self {
        Self {
            calls: AtomicUsize::new(0),
            script: Mutex::new(script),
            seen_keys: Mutex::new(vec![]),
        }
    }
    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}
impl Effector for Remote {
    fn dispatch(&self, _tool: &str, _args: &str, key: &str) -> Outcome {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.seen_keys.lock().unwrap().push(key.into());
        let mut s = self.script.lock().unwrap();
        if s.len() > 1 {
            s.remove(0)
        } else {
            s[0].clone()
        }
    }
}

fn spec<'a>(run: &'a str, key: &'a str, safe: bool) -> EffectSpec<'a> {
    EffectSpec {
        run,
        step: "pay",
        key,
        tool: "bank.transfer",
        args: "{\"to\":\"x\",\"eur\":5}",
        safe,
        reversible: false,
    }
}

/// The step runner of the tests: performs one effect through the engine.
struct Pay<'a> {
    e: &'a Engine<'a>,
    run: String,
    remote: &'a Remote,
    safe: bool,
}
impl StepRunner for Pay<'_> {
    fn run(&self, _s: &str, _d: &BTreeMap<String, String>) -> Result<String, String> {
        self.e
            .effect(&spec(&self.run, "pay-1", self.safe), self.remote, 0)
            .map_err(|e| e.message)
    }
}

#[test]
fn the_same_idempotency_key_never_dispatches_twice() {
    let s = Store::open(&db("dedupe")).unwrap();
    let e = Engine::new(&s);
    let run = one_step(&e);
    let r = Remote::new(vec![Outcome::Done("receipt-1".into())]);
    assert_eq!(
        e.effect(&spec(&run, "k1", false), &r, 0).unwrap(),
        "receipt-1"
    );
    assert_eq!(
        e.effect(&spec(&run, "k1", false), &r, 0).unwrap(),
        "receipt-1",
        "the recorded result is returned"
    );
    assert_eq!(r.calls(), 1);
    assert_eq!(
        r.seen_keys.lock().unwrap().as_slice(),
        ["k1"],
        "the key travels with the call"
    );
    // The same key for another action is a mistake, not a replay.
    let mut other = spec(&run, "k1", false);
    other.args = "{\"to\":\"y\",\"eur\":9}";
    assert_eq!(
        e.effect(&other, &r, 0).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    let mut other = spec(&run, "k1", false);
    other.tool = "bank.close";
    assert_eq!(
        e.effect(&other, &r, 0).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(r.calls(), 1);
    // A different key is a different effect.
    e.effect(&spec(&run, "k2", false), &r, 0).unwrap();
    assert_eq!(r.calls(), 2);
}

#[test]
fn test_workflow_002_a_loss_after_dispatch_enters_reconciliation_and_is_never_blindly_retried() {
    let s = Store::open(&db("lost")).unwrap();
    let e = Engine::new(&s);
    let run = one_step(&e);
    let remote = Remote::new(vec![Outcome::Lost]);
    let pay = Pay {
        e: &e,
        run: run.clone(),
        remote: &remote,
        safe: false,
    };
    assert_eq!(e.tick(&run, &pay, 0, 1).unwrap(), RunState::Reconciling);
    assert_eq!(remote.calls(), 1);
    assert_eq!(e.step(&run, "pay").unwrap().state, "RECONCILING");
    let open = e.open_reconciliations(&run).unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(
        (open[0].step.as_str(), open[0].key.as_str()),
        ("pay", "pay-1")
    );
    // Time passes and the scheduler is asked again and again: still no second dispatch.
    for t in [0, 60_000, 600_000] {
        assert_eq!(e.tick(&run, &pay, t, 1).unwrap(), RunState::Reconciling);
    }
    assert_eq!(remote.calls(), 1, "no blind retry");
    // A direct second attempt with the same key is refused too, and opens no second record.
    assert_eq!(
        e.effect(&spec(&run, "pay-1", false), &remote, 0)
            .unwrap_err()
            .code,
        ErrorCode::CapabilityUnavailable
    );
    assert_eq!(remote.calls(), 1);
    assert_eq!(e.open_reconciliations(&run).unwrap().len(), 1);
}

#[test]
fn the_owner_resolves_a_reconciliation_as_applied_or_not_applied() {
    // Applied: the step is done with the attested result and nothing is dispatched again.
    let s = Store::open(&db("applied")).unwrap();
    let e = Engine::new(&s);
    let run = one_step(&e);
    let remote = Remote::new(vec![Outcome::Lost]);
    let pay = Pay {
        e: &e,
        run: run.clone(),
        remote: &remote,
        safe: false,
    };
    e.tick(&run, &pay, 0, 1).unwrap();
    let id = e.open_reconciliations(&run).unwrap().remove(0).id;
    e.resolve(&id, Some("receipt-from-bank-statement"), 5)
        .unwrap();
    assert_eq!(
        e.step(&run, "pay").unwrap().state,
        "SUCCEEDED",
        "the attested step is finished at once"
    );
    assert_eq!(e.run(&run).unwrap().0, RunState::Queued);
    assert_eq!(e.tick(&run, &pay, 0, 1).unwrap(), RunState::Succeeded);
    assert_eq!(remote.calls(), 1);
    assert_eq!(
        e.step(&run, "pay").unwrap().result.as_deref(),
        Some("receipt-from-bank-statement")
    );
    assert_eq!(
        e.resolve(&id, None, 6).unwrap_err().code,
        ErrorCode::InvalidArgument,
        "only an open reconciliation"
    );

    // Not applied: the key is free again and the step runs once more, with the same key.
    let s = Store::open(&db("notapplied")).unwrap();
    let e = Engine::new(&s);
    let run = one_step(&e);
    let remote = Remote::new(vec![Outcome::Lost, Outcome::Done("receipt-2".into())]);
    let pay = Pay {
        e: &e,
        run: run.clone(),
        remote: &remote,
        safe: false,
    };
    e.tick(&run, &pay, 0, 1).unwrap();
    let id = e.open_reconciliations(&run).unwrap().remove(0).id;
    e.resolve(&id, None, 5).unwrap();
    assert_eq!(e.tick(&run, &pay, 0, 1).unwrap(), RunState::Succeeded);
    assert_eq!(remote.calls(), 2);
    assert_eq!(
        remote.seen_keys.lock().unwrap().as_slice(),
        ["pay-1", "pay-1"]
    );
}

#[test]
fn a_safe_operation_is_retried_with_the_same_key_after_a_loss() {
    let s = Store::open(&db("safe")).unwrap();
    let e = Engine::new(&s);
    let run = one_step(&e);
    let remote = Remote::new(vec![Outcome::Lost, Outcome::Done("fetched".into())]);
    let pay = Pay {
        e: &e,
        run: run.clone(),
        remote: &remote,
        safe: true,
    };
    assert_eq!(
        e.tick(&run, &pay, 0, 1).unwrap(),
        RunState::Queued,
        "waits for the backoff, no reconciliation"
    );
    assert!(e.open_reconciliations(&run).unwrap().is_empty());
    assert_eq!(e.tick(&run, &pay, 60_000, 1).unwrap(), RunState::Succeeded);
    assert_eq!(remote.calls(), 2);
    assert_eq!(
        remote.seen_keys.lock().unwrap().as_slice(),
        ["pay-1", "pay-1"]
    );
}

#[test]
fn a_definite_failure_leaves_no_trace_and_may_be_retried() {
    let s = Store::open(&db("failed")).unwrap();
    let e = Engine::new(&s);
    let run = one_step(&e);
    let remote = Remote::new(vec![
        Outcome::Failed("card declined".into()),
        Outcome::Done("ok".into()),
    ]);
    assert_eq!(
        e.effect(&spec(&run, "k", false), &remote, 0)
            .unwrap_err()
            .code,
        ErrorCode::CapabilityUnavailable
    );
    let n: i64 = s
        .read(|c| c.query_row("SELECT COUNT(*) FROM wf_effects", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(n, 0, "nothing was applied, so nothing is recorded");
    assert_eq!(e.effect(&spec(&run, "k", false), &remote, 0).unwrap(), "ok");
}

#[test]
fn a_crash_after_the_intent_was_recorded_goes_to_reconciliation_on_recovery() {
    let path = db("crash");
    let run;
    {
        let s = Store::open(&path).unwrap();
        let e = Engine::new(&s);
        run = one_step(&e);
        struct Dies;
        impl Effector for Dies {
            fn dispatch(&self, _t: &str, _a: &str, _k: &str) -> Outcome {
                panic!("power cut while the request was in flight");
            }
        }
        struct Step<'a>(&'a Engine<'a>, String);
        impl StepRunner for Step<'_> {
            fn run(&self, _s: &str, _d: &BTreeMap<String, String>) -> Result<String, String> {
                self.0
                    .effect(&spec(&self.1, "pay-1", false), &Dies, 0)
                    .map_err(|e| e.message)
            }
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            e.tick(&run, &Step(&e, run.clone()), 0, 1)
        }));
        assert!(r.is_err());
    }
    let s = Store::open(&path).unwrap();
    let e = Engine::new(&s);
    e.recover().unwrap();
    assert_eq!(
        e.step(&run, "pay").unwrap().state,
        "RECONCILING",
        "an unsafe effect with a recorded intent is not re-run"
    );
    assert_eq!(e.run(&run).unwrap().0, RunState::Reconciling);
    assert_eq!(e.open_reconciliations(&run).unwrap().len(), 1);
    // Recovery twice does not open a second one.
    e.recover().unwrap();
    assert_eq!(e.open_reconciliations(&run).unwrap().len(), 1);
}

#[test]
fn compensation_is_explicit_and_never_claimed_for_an_irreversible_effect() {
    let s = Store::open(&db("comp")).unwrap();
    let e = Engine::new(&s);
    let run = one_step(&e);
    let remote = Remote::new(vec![Outcome::Done("r".into())]);
    // Irreversible (a sent message): compensation is refused and the effect stays recorded as done.
    e.effect(&spec(&run, "sent", false), &remote, 0).unwrap();
    let undone = AtomicUsize::new(0);
    let err = e
        .compensate(&run, "sent", |_| {
            undone.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::CapabilityUnavailable);
    assert_eq!(undone.load(Ordering::SeqCst), 0);
    // Reversible: the compensator gets the recorded result, runs once, and the key is spent.
    let mut rev = spec(&run, "booked", false);
    rev.reversible = true;
    e.effect(&rev, &remote, 0).unwrap();
    e.compensate(&run, "booked", |res| {
        assert_eq!(res, "r");
        undone.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert_eq!(undone.load(Ordering::SeqCst), 1);
    assert!(
        e.compensate(&run, "booked", |_| Ok(())).is_err(),
        "not twice"
    );
    assert_eq!(
        e.effect(&rev, &remote, 0).unwrap_err().code,
        ErrorCode::InvalidArgument,
        "a compensated key is spent"
    );
    // A compensator that fails leaves the effect as done, so it can be tried again.
    let mut rev2 = spec(&run, "booked2", false);
    rev2.reversible = true;
    e.effect(&rev2, &remote, 0).unwrap();
    assert!(e
        .compensate(&run, "booked2", |_| Err("refund refused".into()))
        .is_err());
    e.compensate(&run, "booked2", |_| Ok(())).unwrap();
    assert!(e.compensate(&run, "never-existed", |_| Ok(())).is_err());
}

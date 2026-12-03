//! Persistent DAG scheduler (REQ-WORKFLOW-001/003, TEST-WORKFLOW-001/003).

use jarvis_contracts::ErrorCode;
use jarvis_store::Store;
use jarvis_workflow::{Engine, RunState, Spec, StepRunner, StepSpec};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

fn db(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jwf-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("jarvis.db")
}

fn step(name: &str, deps: &[&str]) -> StepSpec {
    StepSpec {
        name: name.into(),
        deps: deps.iter().map(|d| (*d).into()).collect(),
        priority: 0,
        max_attempts: 1,
        when: None,
    }
}

fn spec(steps: Vec<StepSpec>) -> Spec {
    Spec {
        priority: 0,
        deadline_ms: 1_000_000,
        steps,
    }
}

/// Records every step it runs, in order; a step named in `fail` fails the first `n` times.
#[derive(Default)]
struct Log {
    ran: Mutex<Vec<String>>,
    fail: Mutex<BTreeMap<String, u32>>,
    answers: BTreeMap<String, String>,
}
impl Log {
    fn ran(&self) -> Vec<String> {
        self.ran.lock().unwrap().clone()
    }
}
impl StepRunner for Log {
    fn run(&self, step: &str, deps: &BTreeMap<String, String>) -> Result<String, String> {
        self.ran.lock().unwrap().push(step.to_string());
        let mut f = self.fail.lock().unwrap();
        if let Some(n) = f.get_mut(step) {
            if *n > 0 {
                *n -= 1;
                return Err("boom".into());
            }
        }
        let seen: Vec<&str> = deps.keys().map(String::as_str).collect();
        Ok(self
            .answers
            .get(step)
            .cloned()
            .unwrap_or_else(|| format!("{step}<-{}", seen.join(","))))
    }
}

#[test]
fn test_workflow_001_dependencies_run_in_order_and_results_flow_down() {
    let s = Store::open(&db("order")).unwrap();
    let e = Engine::new(&s);
    // d needs b and c, which both need a.
    let id = e
        .create(
            &spec(vec![
                step("d", &["b", "c"]),
                step("b", &["a"]),
                step("c", &["a"]),
                step("a", &[]),
            ]),
            0,
        )
        .unwrap();
    let log = Log::default();
    assert_eq!(e.tick(&id, &log, 0, 1).unwrap(), RunState::Succeeded);
    let ran = log.ran();
    let pos = |n: &str| ran.iter().position(|x| x == n).unwrap();
    assert_eq!(ran.len(), 4);
    assert!(
        pos("a") < pos("b") && pos("a") < pos("c") && pos("b") < pos("d") && pos("c") < pos("d"),
        "{ran:?}"
    );
    assert_eq!(
        e.step(&id, "d").unwrap().result.as_deref(),
        Some("d<-b,c"),
        "a step sees the results of its dependencies"
    );
}

#[test]
fn test_workflow_001_a_cycle_or_a_bad_graph_is_rejected_and_nothing_is_stored() {
    let s = Store::open(&db("cycle")).unwrap();
    let e = Engine::new(&s);
    let mut big = Vec::new();
    for i in 0..201 {
        big.push(step(&format!("s{i}"), &[]));
    }
    let bad = vec![
        vec![step("a", &["b"]), step("b", &["a"])],
        vec![step("a", &["a"])],
        vec![step("a", &["b"]), step("b", &["c"]), step("c", &["a"])],
        vec![step("a", &["missing"])],
        vec![step("a", &[]), step("a", &[])],
        vec![],
        vec![step("", &[])],
        big,
    ];
    for steps in bad {
        let err = e.create(&spec(steps), 0).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument);
    }
    let mut zero = step("a", &[]);
    zero.max_attempts = 0;
    assert!(e.create(&spec(vec![zero]), 0).is_err());
    let mut cond = step("a", &[]);
    cond.when = Some(("zzz".into(), "x".into()));
    assert!(
        e.create(&spec(vec![cond]), 0).is_err(),
        "a condition must refer to a dependency"
    );
    let n: i64 = s
        .read(|c| c.query_row("SELECT COUNT(*) FROM wf_runs", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(n, 0);
}

#[test]
fn priorities_decide_the_order_and_independent_steps_can_run_in_parallel() {
    let s = Store::open(&db("prio")).unwrap();
    let e = Engine::new(&s);
    let mut low = step("a_low", &[]);
    low.priority = 1;
    let mut high = step("c_high", &[]);
    high.priority = 9;
    let id = e
        .create(&spec(vec![low, step("b_mid", &[]), high]), 0)
        .unwrap();
    let log = Log::default();
    e.tick(&id, &log, 0, 1).unwrap();
    assert_eq!(log.ran(), ["c_high", "a_low", "b_mid"]);

    struct Gate(std::sync::Barrier);
    impl StepRunner for Gate {
        fn run(&self, _s: &str, _d: &BTreeMap<String, String>) -> Result<String, String> {
            self.0.wait(); // returns only when three steps are inside at the same time
            Ok("ok".into())
        }
    }
    let id = e
        .create(
            &spec(vec![step("x", &[]), step("y", &[]), step("z", &[])]),
            0,
        )
        .unwrap();
    assert_eq!(
        e.tick(&id, &Gate(std::sync::Barrier::new(3)), 0, 3)
            .unwrap(),
        RunState::Succeeded
    );
}

#[test]
fn a_branch_runs_only_when_its_condition_holds_and_skips_what_depends_on_it() {
    let s = Store::open(&db("branch")).unwrap();
    let e = Engine::new(&s);
    let mut yes = step("on_ok", &["check"]);
    yes.when = Some(("check".into(), "ok".into()));
    let mut no = step("on_bad", &["check"]);
    no.when = Some(("check".into(), "bad".into()));
    let id = e
        .create(
            &spec(vec![
                step("check", &[]),
                yes,
                no,
                step("after_bad", &["on_bad"]),
                step("after_ok", &["on_ok"]),
            ]),
            0,
        )
        .unwrap();
    let mut log = Log::default();
    log.answers.insert("check".into(), "ok".into());
    assert_eq!(e.tick(&id, &log, 0, 1).unwrap(), RunState::Succeeded);
    assert_eq!(log.ran(), ["check", "on_ok", "after_ok"]);
    assert_eq!(e.step(&id, "on_bad").unwrap().state, "SKIPPED");
    assert_eq!(e.step(&id, "after_bad").unwrap().state, "SKIPPED");
}

#[test]
fn retries_back_off_then_give_up_and_fail_the_run() {
    let s = Store::open(&db("retry")).unwrap();
    let e = Engine::new(&s);
    let mut flaky = step("flaky", &[]);
    flaky.max_attempts = 3;
    let id = e
        .create(&spec(vec![flaky, step("after", &["flaky"])]), 0)
        .unwrap();
    let log = Log::default();
    log.fail.lock().unwrap().insert("flaky".into(), 2);
    assert_eq!(
        e.tick(&id, &log, 0, 1).unwrap(),
        RunState::Queued,
        "waits for the retry time"
    );
    assert_eq!(log.ran(), ["flaky"]);
    assert_eq!(
        e.tick(&id, &log, 0, 1).unwrap(),
        RunState::Queued,
        "not before the backoff has passed"
    );
    assert_eq!(log.ran().len(), 1);
    e.tick(&id, &log, 60_000, 1).unwrap();
    assert_eq!(e.tick(&id, &log, 120_000, 1).unwrap(), RunState::Succeeded);
    assert_eq!(
        e.step(&id, "flaky").unwrap().attempts,
        2,
        "two failed attempts were counted"
    );

    let id = e
        .create(
            &spec(vec![
                {
                    let mut f = step("dead", &[]);
                    f.max_attempts = 2;
                    f
                },
                step("never", &["dead"]),
            ]),
            0,
        )
        .unwrap();
    let log = Log::default();
    log.fail.lock().unwrap().insert("dead".into(), 99);
    e.tick(&id, &log, 0, 1).unwrap();
    assert_eq!(e.tick(&id, &log, 60_000, 1).unwrap(), RunState::Failed);
    assert_eq!(log.ran(), ["dead", "dead"]);
    assert_eq!(
        e.step(&id, "never").unwrap().state,
        "PENDING",
        "nothing after a failed step ever starts"
    );
}

#[test]
fn an_expired_deadline_stops_the_run_with_a_typed_error() {
    let s = Store::open(&db("deadline")).unwrap();
    let e = Engine::new(&s);
    let id = e
        .create(
            &Spec {
                priority: 0,
                deadline_ms: 500,
                steps: vec![step("a", &[])],
            },
            0,
        )
        .unwrap();
    let log = Log::default();
    let err = e.tick(&id, &log, 501, 1).unwrap_err();
    assert_eq!(err.code, ErrorCode::DeadlineExceeded);
    assert!(log.ran().is_empty());
    assert_eq!(e.run(&id).unwrap().0, RunState::Failed);
}

#[test]
fn test_workflow_003_a_restart_resumes_from_the_last_committed_checkpoint() {
    let path = db("restart");
    let id;
    let log = Log::default();
    {
        let s = Store::open(&path).unwrap();
        let e = Engine::new(&s);
        id = e
            .create(
                &spec(vec![step("a", &[]), step("b", &["a"]), step("c", &["b"])]),
                0,
            )
            .unwrap();
        // The process dies while `b` is running: the runner panics after `a` was committed.
        struct Crash<'a>(&'a Log);
        impl StepRunner for Crash<'_> {
            fn run(&self, s: &str, d: &BTreeMap<String, String>) -> Result<String, String> {
                if s == "b" {
                    self.0.ran.lock().unwrap().push("b-crashed".into());
                    panic!("power cut");
                }
                self.0.run(s, d)
            }
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            e.tick(&id, &Crash(&log), 0, 1)
        }));
        assert!(r.is_err());
        assert_eq!(
            e.step(&id, "b").unwrap().state,
            "RUNNING",
            "the claim was committed before the crash"
        );
    }
    let s = Store::open(&path).unwrap(); // a new process
    let e = Engine::new(&s);
    assert_eq!(e.step(&id, "a").unwrap().state, "SUCCEEDED");
    assert_eq!(e.recover().unwrap(), 1, "one interrupted step is put back");
    assert_eq!(e.step(&id, "b").unwrap().state, "PENDING");
    assert_eq!(e.tick(&id, &log, 0, 1).unwrap(), RunState::Succeeded);
    assert_eq!(
        log.ran(),
        ["a", "b-crashed", "b", "c"],
        "`a` was not run again"
    );
    assert_eq!(e.step(&id, "c").unwrap().result.as_deref(), Some("c<-b"));
}

#[test]
fn pause_resume_and_cancel_are_cooperative_and_use_the_revision() {
    let s = Store::open(&db("cas")).unwrap();
    let e = Engine::new(&s);
    let id = e
        .create(&spec(vec![step("a", &[]), step("b", &["a"])]), 0)
        .unwrap();
    let (st, rev) = e.run(&id).unwrap();
    assert_eq!(st, RunState::Queued);
    let rev2 = e.pause(&id, rev).unwrap();
    assert!(rev2 > rev);
    let log = Log::default();
    assert_eq!(e.tick(&id, &log, 0, 1).unwrap(), RunState::Paused);
    assert!(log.ran().is_empty(), "a paused run starts nothing");
    // Two writers read the same revision: the second one loses.
    let rev3 = e.resume(&id, rev2).unwrap();
    let lost = e.cancel(&id, rev2).unwrap_err();
    assert_eq!(lost.code, ErrorCode::InvalidArgument);
    assert_eq!(e.run(&id).unwrap(), (RunState::Queued, rev3));
    assert!(
        e.resume(&id, rev3).is_err(),
        "only a paused run can be resumed"
    );

    // Cancel while a step is running: that step finishes, nothing after it starts.
    struct CancelDuring<'a>(&'a Engine<'a>, String);
    impl StepRunner for CancelDuring<'_> {
        fn run(&self, _s: &str, _d: &BTreeMap<String, String>) -> Result<String, String> {
            let (_, rev) = self.0.run(&self.1).unwrap();
            self.0.cancel(&self.1, rev).unwrap();
            Ok("done".into())
        }
    }
    assert_eq!(
        e.tick(&id, &CancelDuring(&e, id.clone()), 0, 1).unwrap(),
        RunState::Cancelled
    );
    assert_eq!(e.step(&id, "a").unwrap().state, "SUCCEEDED");
    assert_eq!(e.step(&id, "b").unwrap().state, "PENDING");
    assert_eq!(e.tick(&id, &log, 0, 1).unwrap(), RunState::Cancelled);
    assert!(log.ran().is_empty());
}

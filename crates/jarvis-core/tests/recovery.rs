//! Recovery tests with real child processes and a real core crash (REQ-SYSTEM-CORE-002,
//! REQ-RECOVERY-001, REQ-RECOVERY-002).

use jarvis_contracts::ErrorCode;
use jarvis_core::policy::{AllowList, Executor, Gate};
use jarvis_core::recovery::{self, Incident, Notifier, Resolution};
use jarvis_core::{Core, CoreConfig, State};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jrec-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg_at(data: &Path) -> CoreConfig {
    let mut c = CoreConfig::new(data, &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.backoff_base_ms = 100;
    c.backoff_cap_ms = 1_000;
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 700;
    c.ready_timeout_ms = 3_000;
    c.stable_after_ms = 600_000;
    c
}

/// For tests whose subject is not heartbeat detection: a shared CI runner can stall the worker for longer than
/// 700 ms, and a worker restarted for that reason delays the task under test (seen on main, 2026-12-06).
fn cfg_tolerant(data: &Path) -> CoreConfig {
    let mut c = cfg_at(data);
    c.hb_timeout_ms = 5_000;
    c
}

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[cfg(unix)]
fn signal(pid: u32, sig: &str) -> bool {
    Command::new("kill")
        .args([sig, &pid.to_string()])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Windows has no signals: `-0` asks whether the process exists, anything else ends it hard (there is
/// no graceful terminate for a console process, so the SIGTERM test is Unix only).
#[cfg(windows)]
fn signal(pid: u32, sig: &str) -> bool {
    if sig == "-0" {
        return Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .is_ok_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split_whitespace()
                    .any(|w| w == pid.to_string())
            });
    }
    Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn state(core: &Core, id: &str) -> String {
    core.task_state(id).unwrap_or_default()
}

fn gate_count(fail: bool) -> (Gate, Arc<AtomicUsize>) {
    struct Counting(Arc<AtomicUsize>, bool);
    impl Executor for Counting {
        fn execute(&self, _: &str, _: &str) -> Result<String, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            if self.1 {
                Err("tool failed".into())
            } else {
                Ok("ok".into())
            }
        }
    }
    let n = Arc::new(AtomicUsize::new(0));
    (
        Gate::new(
            Arc::new(AllowList(vec!["tool.echo".into()])),
            Arc::new(Counting(n.clone(), fail)),
        ),
        n,
    )
}

/// Child half of the crash test: a core whose tool hangs after its intent is durably recorded.
#[test]
fn crash_child() {
    let Ok(dir) = std::env::var("JARVIS_CRASH_DIR") else {
        return;
    };
    struct Hang;
    impl Executor for Hang {
        fn execute(&self, _: &str, _: &str) -> Result<String, String> {
            println!("EXECUTING");
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
    }
    let gate = Gate::new(
        Arc::new(AllowList(vec!["tool.echo".into()])),
        Arc::new(Hang),
    );
    let core = Core::start(cfg_at(&PathBuf::from(dir).join("data")), gate).unwrap();
    core.submit("300 propose:tool.echo", "effectful", 60_000)
        .unwrap();
    core.submit("2500", "pure", 60_000).unwrap();
    println!("SUBMITTED");
    std::thread::sleep(Duration::from_secs(3600));
}

fn task_by_payload(core: &Core, needle: &str) -> String {
    core.store()
        .read(|c| c.query_row("SELECT aggregate_id FROM events WHERE kind='task.queued' AND CAST(payload AS TEXT) LIKE ?1", [format!("%{needle}%")], |r| r.get(0)))
        .unwrap()
}

fn effect_status(core: &Core, id: &str) -> Option<String> {
    core.store()
        .read(|c| {
            c.query_row(
                "SELECT status FROM effect_log WHERE task_id=?1",
                [id],
                |r| r.get(0),
            )
        })
        .ok()
}

#[test]
fn test_system_core_002_core_crash_after_effect_dispatch_is_reconciled_not_repeated() {
    let dir = tmp("crash");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "crash_child", "--nocapture", "--test-threads=1"])
        .env("JARVIS_CRASH_DIR", &dir)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut seen_exec = false;
    for line in BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
    {
        if line == "EXECUTING" {
            seen_exec = true;
            break;
        }
    }
    assert!(seen_exec, "child never reached the effect");
    child.kill().unwrap(); // the core dies after the effect was dispatched, before any result was recorded
    let _ = child.wait();

    let (gate, executed) = gate_count(false);
    let core = Core::start(cfg_tolerant(&dir.join("data")), gate).unwrap();
    let effectful = task_by_payload(&core, "propose:tool.echo");
    let pure = task_by_payload(&core, "2500");
    // The ambiguous task is parked, not replayed.
    assert_eq!(state(&core, &effectful), "NEEDS_RECONCILIATION");
    let open = core.open_reconciliations().unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].task_id, effectful);
    assert_eq!(effect_status(&core, &effectful).as_deref(), Some("INTENT"));
    // The task with no effect record is safe and is replayed to completion exactly once.
    assert!(
        wait(30, || state(&core, &pure) == "DONE"),
        "pure interrupted task must be replayed (state: {})",
        state(&core, &pure)
    );
    assert_eq!(core.done_events(&pure), 1);
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(
        executed.load(Ordering::SeqCst),
        0,
        "the ambiguous effect must not be re-run automatically"
    );
    assert_eq!(state(&core, &effectful), "NEEDS_RECONCILIATION");
    let cps = core.checkpoints(&effectful);
    assert!(
        cps.contains(&"effect:intent:tool.echo".to_string())
            && cps.contains(&"reconciliation:opened".to_string()),
        "{cps:?}"
    );
    // Owner decides the effect did not happen: it runs again, once, and completes.
    core.resolve_reconciliation(&open[0].id, Resolution::Retry)
        .unwrap();
    assert!(wait(15, || state(&core, &effectful) == "DONE"));
    assert_eq!(executed.load(Ordering::SeqCst), 1);
    assert_eq!(
        (
            core.done_events(&effectful),
            effect_status(&core, &effectful).as_deref()
        ),
        (1, Some("DONE"))
    );
    assert!(core.open_reconciliations().unwrap().is_empty());
    core.shutdown();
}

#[test]
fn test_system_core_002_worker_death_after_effect_does_not_repeat_the_effect() {
    let (gate, executed) = gate_count(false);
    let core = Core::start(cfg_at(&tmp("wdeath").join("data")), gate).unwrap();
    let id = core.submit("1500 propose:tool.echo", "k", 60_000).unwrap();
    assert!(wait(5, || effect_status(&core, &id).as_deref() == Some("DONE")));
    let old = core.health().worker_pid.unwrap();
    assert!(signal(old, "-9"));
    assert!(
        wait(15, || state(&core, &id) == "DONE"),
        "redelivered task completes"
    );
    assert_eq!(
        executed.load(Ordering::SeqCst),
        1,
        "the redelivered proposal is answered from the effect log"
    );
    assert_eq!(
        core.done_result(&id).as_deref(),
        Some("proposed:ALLOWED"),
        "worker is told the effect is already done"
    );
    assert_eq!(core.done_events(&id), 1);
    let cps = core.checkpoints(&id);
    assert_eq!(
        cps.iter().filter(|c| c.starts_with("effect:done")).count(),
        1,
        "{cps:?}"
    );
    assert!(
        cps.iter().filter(|c| *c == "dispatched").count() >= 2,
        "it was dispatched again after the crash"
    );
    core.shutdown();
}

#[test]
fn failed_tool_is_ambiguous_and_owner_can_attest_or_fail_the_task() {
    let (gate, executed) = gate_count(true);
    let core = Core::start(cfg_at(&tmp("ambig").join("data")), gate).unwrap();
    let a = core.submit("100 propose:tool.echo", "a", 60_000).unwrap();
    assert!(wait(10, || state(&core, &a) == "NEEDS_RECONCILIATION"));
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        executed.load(Ordering::SeqCst),
        1,
        "no automatic retry of an ambiguous effect"
    );
    assert_eq!(
        core.done_events(&a),
        0,
        "worker's later DONE must not complete a parked task"
    );
    let rec = core.open_reconciliations().unwrap();
    // Owner says the effect did happen: replay completes without executing the tool again.
    core.resolve_reconciliation(&rec[0].id, Resolution::EffectHappened)
        .unwrap();
    assert!(wait(10, || state(&core, &a) == "DONE"));
    assert_eq!(
        (executed.load(Ordering::SeqCst), core.done_events(&a)),
        (1, 1)
    );
    // Second task: owner gives up.
    let b = core.submit("100 propose:tool.echo", "b", 60_000).unwrap();
    assert!(wait(10, || state(&core, &b) == "NEEDS_RECONCILIATION"));
    let rec = core.open_reconciliations().unwrap();
    core.resolve_reconciliation(&rec[0].id, Resolution::Fail)
        .unwrap();
    assert_eq!(state(&core, &b), "FAILED");
    assert!(core.open_reconciliations().unwrap().is_empty());
    core.shutdown();
}

struct Recording(Mutex<Vec<Incident>>);

impl Notifier for Recording {
    fn channel(&self) -> &str {
        "test"
    }
    fn notify(&self, i: &Incident) -> Result<(), String> {
        self.0.lock().unwrap().push(i.clone());
        Ok(())
    }
}

/// Kills the worker that is running now and returns its pid. `health().worker_pid` can still name a worker
/// that was killed a moment ago and has not been replaced yet (on a Windows runner the replacement is
/// slow), so this only kills a pid that is alive, and tries again until one is.
fn kill_running_worker(core: &Core) -> u32 {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(15) {
        if let Some(pid) = core.health().worker_pid {
            if signal(pid, "-0") && signal(pid, "-9") {
                return pid;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("no running worker to kill within 15 s");
}

fn count(core: &Core, sql: &str) -> i64 {
    core.store()
        .read(|c| c.query_row(sql, [], |r| r.get(0)))
        .unwrap()
}

#[test]
fn test_recovery_001_repeated_failures_quarantine_suspend_notify_and_can_resume() {
    let mut c = cfg_at(&tmp("incident").join("data"));
    c.max_consecutive_failures = 2;
    let notifier = Arc::new(Recording(Mutex::new(vec![])));
    let core = Core::start_with(c, Gate::default(), notifier.clone()).unwrap();
    let work = core
        .submit("20000 secret-canary-xyz", "work", 60_000)
        .unwrap();
    // Long enough that no slow machine can finish it between a worker's start and the next kill (on a
    // Windows runner a kill takes far longer than the 100 ms this used to be, and the task completed
    // before the quarantine could suspend it).
    let queued = core.submit("5000", "queued-behind", 60_000).unwrap();
    assert!(wait(5, || core.health().inflight == 2));
    for _ in 0..2 {
        let old = kill_running_worker(&core);
        assert!(wait(10, || core
            .health()
            .worker_pid
            .is_some_and(|p| p != old)));
    }
    kill_running_worker(&core);
    assert!(
        wait(10, || core.health().quarantined),
        "repeated failures must quarantine"
    );
    // The flag is published first, on purpose: it closes admission at once. Suspending the pending
    // work and recording the incident follow within milliseconds, so wait for them before judging.
    assert!(
        wait(10, || {
            core.incidents().len() == 1
                && state(&core, &work) == "SUSPENDED"
                && state(&core, &queued) == "SUSPENDED"
        }),
        "quarantine must finish: pending work suspended and the incident recorded (incidents {}, work {}, queued {}, quarantined {})",
        core.incidents().len(),
        state(&core, &work),
        state(&core, &queued),
        core.health().quarantined
    );
    // Quarantine: worker isolated, work suspended, owner notified, safe mode, evidence kept and redacted.
    assert_eq!(
        (core.state(), core.health().worker_pid),
        (State::Degraded, None)
    );
    assert_eq!(
        (state(&core, &work), state(&core, &queued)),
        ("SUSPENDED".into(), "SUSPENDED".into())
    );
    assert_eq!(
        core.submit("1", "k", 1000).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
    let got = notifier.0.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].kind, "worker.crash_loop");
    assert_eq!(core.incidents().len(), 1);
    let (_, kind, detail) = core.incidents()[0].clone();
    assert_eq!(
        (kind.as_str(), detail.as_str()),
        ("worker.crash_loop", "3 consecutive worker failures")
    );
    assert!(
        !detail.contains("canary") && !got[0].detail.contains("canary"),
        "incident evidence must be redacted"
    );
    assert_eq!(count(&core, "SELECT COUNT(*) FROM notifications"), 1);
    assert_eq!(
        count(
            &core,
            "SELECT COUNT(*) FROM events WHERE kind='incident.opened'"
        ),
        1
    );
    // Owner resumes: worker restarts, suspended work runs once.
    core.resume();
    assert!(wait(15, || state(&core, &queued) == "DONE"));
    assert!(!core.health().quarantined);
    assert!(wait(5, || core.state() == State::Ready));
    assert_eq!(core.done_events(&queued), 1);
    assert!(core.submit("1", "after-resume", 1000).is_ok());
    core.shutdown();
}

#[test]
fn test_recovery_001_protocol_violations_isolate_the_worker_and_notify() {
    let notifier = Arc::new(Recording(Mutex::new(vec![])));
    let core = Core::start_with(
        cfg_at(&tmp("viol").join("data")),
        Gate::default(),
        notifier.clone(),
    )
    .unwrap();
    let id = core.submit("10 garbage", "g", 60_000).unwrap();
    assert!(
        wait(10, || core.health().quarantined),
        "a misbehaving worker must be isolated"
    );
    assert_eq!(core.health().worker_pid, None);
    // The quarantine flag can be seen a moment before the task's state and the notification are recorded.
    assert!(
        wait(10, || state(&core, &id) == "SUSPENDED"),
        "the task must be suspended, was {}",
        state(&core, &id)
    );
    assert!(
        wait(10, || !notifier.0.lock().unwrap().is_empty()),
        "the owner must be notified"
    );
    let got = notifier.0.lock().unwrap().clone();
    assert_eq!(
        (got.len(), got[0].kind.as_str()),
        (1, "worker.protocol_violations")
    );
    assert!(got[0].detail.starts_with("4 protocol violations"));
    assert!(!got[0].detail.contains("garbage"));
    core.shutdown();
}

fn fixture_store(dir: &Path) -> jarvis_store::Store {
    let s = jarvis_store::Store::open(&dir.join("jarvis.db")).unwrap();
    let sess = s.create_session("core").unwrap();
    s.write(|tx| {
        for (id, state, payload) in [("t-done", "DONE", "1"), ("t-running", "RUNNING", "2"), ("t-ambiguous", "RUNNING", "3"), ("t-queued", "QUEUED", "4")] {
            tx.execute("INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES (?1, ?2, ?3, 1, 4102444800000)", (id, &sess, state))?;
            jarvis_store::events::publish_in(tx, id, "task.queued", payload.as_bytes())?;
        }
        tx.execute("INSERT INTO effect_log(id, task_id, tool, arg_hash, status, created_at) VALUES ('e1', 't-ambiguous', 'tool.echo', 'h', 'INTENT', 1)", [])?;
        Ok(())
    })
    .unwrap();
    s.put_object(b"synthetic restore fixture").unwrap();
    s
}

#[test]
fn test_recovery_002_restore_to_clean_profile_verifies_hashes_schema_and_reconciles_tasks() {
    let root = tmp("restore");
    let live = root.join("live");
    std::fs::create_dir_all(&live).unwrap();
    let s = fixture_store(&live);
    recovery::backup_with_manifest(&s, &root.join("bk")).unwrap();
    let manifest = std::fs::read_to_string(root.join("bk/MANIFEST")).unwrap();
    assert!(
        manifest.contains("db_sha256=")
            && manifest.contains(&format!("schema_version={}", jarvis_store::migrate::LATEST))
    );

    let profile = root.join("clean-profile");
    let rep = recovery::restore(&root.join("bk"), &profile).unwrap();
    assert_eq!(rep.schema_version, jarvis_store::migrate::LATEST);
    assert_eq!(rep.objects_verified, 1);
    assert_eq!(
        (rep.reconcile.flagged, rep.reconcile.replay),
        (1, 2),
        "ambiguous parked; running and queued replayed"
    );
    // The restored profile is a working core: replayed tasks complete once, ambiguous one waits for the owner.
    let (gate, executed) = gate_count(false);
    let core = Core::start(cfg_at(&profile), gate).unwrap();
    assert!(wait(10, || state(&core, "t-running") == "DONE"
        && state(&core, "t-queued") == "DONE"));
    assert_eq!(
        (core.done_events("t-running"), core.done_events("t-queued")),
        (1, 1)
    );
    assert_eq!(state(&core, "t-ambiguous"), "NEEDS_RECONCILIATION");
    assert_eq!(core.open_reconciliations().unwrap().len(), 1);
    assert_eq!(executed.load(Ordering::SeqCst), 0);
    core.shutdown();
    // Restoring into a profile that already has data is refused and leaves it untouched.
    assert_eq!(
        recovery::restore(&root.join("bk"), &profile)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    assert!(profile.join("jarvis.db").exists());
}

#[test]
fn test_recovery_002_tampered_or_incompatible_backups_are_refused_and_leave_no_profile() {
    let root = tmp("restore-bad");
    let live = root.join("live");
    std::fs::create_dir_all(&live).unwrap();
    let s = fixture_store(&live);
    let copy = |name: &str| {
        let d = root.join(name);
        recovery::backup_with_manifest(&s, &d).unwrap();
        d
    };
    // 1. flipped byte in the database
    let d = copy("flip");
    let mut b = std::fs::read(d.join("jarvis.db")).unwrap();
    let n = b.len() / 2;
    b[n] ^= 0xff;
    std::fs::write(d.join("jarvis.db"), b).unwrap();
    let p = root.join("p1");
    assert!(recovery::restore(&d, &p)
        .unwrap_err()
        .message
        .contains("hash mismatch"));
    assert!(!p.exists());
    // 2. edited manifest hash
    let d = copy("manifest");
    let m = std::fs::read_to_string(d.join("MANIFEST")).unwrap();
    let hash = m
        .lines()
        .find_map(|l| l.strip_prefix("db_sha256="))
        .unwrap()
        .to_string();
    std::fs::write(d.join("MANIFEST"), m.replace(&hash, &"0".repeat(64))).unwrap();
    assert!(recovery::restore(&d, &root.join("p2")).is_err());
    // 3. newer schema than this build
    let d = copy("newer");
    let m = std::fs::read_to_string(d.join("MANIFEST")).unwrap();
    let ver = jarvis_store::migrate::LATEST;
    std::fs::write(
        d.join("MANIFEST"),
        m.replace(&format!("schema_version={ver}"), "schema_version=99"),
    )
    .unwrap();
    assert!(recovery::restore(&d, &root.join("p3"))
        .unwrap_err()
        .message
        .contains("newer schema"));
    // 4. valid file hash but an object whose content no longer matches its recorded hash
    s.write(|tx| tx.execute("UPDATE objects SET content = x'00'", []))
        .unwrap();
    let d = copy("object");
    let p = root.join("p4");
    assert!(recovery::restore(&d, &p)
        .unwrap_err()
        .message
        .contains("objects"));
    assert!(
        !p.exists(),
        "a failed restore must not leave a half-restored profile"
    );
    // 5. missing manifest
    std::fs::remove_file(d.join("MANIFEST")).unwrap();
    assert!(recovery::restore(&d, &root.join("p5")).is_err());
}

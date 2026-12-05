//! Integration tests with real child processes: worker supervision, admission control, topology and
//! the authorization boundary (REQ-SYSTEM-CORE-001/003, REQ-ARCHITECTURE-001/002).

use jarvis_contracts::ErrorCode;
use jarvis_core::policy::{AllowList, Executor, Gate};
use jarvis_core::{Core, CoreConfig, State};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jcore-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg(tag: &str) -> CoreConfig {
    let mut c = CoreConfig::new(
        &tmp(tag).join("data"),
        &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")),
    );
    c.backoff_base_ms = 300;
    c.backoff_cap_ms = 2_000;
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 700;
    c.ready_timeout_ms = 3_000;
    c.stable_after_ms = 600_000;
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

fn alive(pid: u32) -> bool {
    signal(pid, "-0")
}

fn done(core: &Core, id: &str) -> bool {
    core.task_state(id).is_ok_and(|s| s == "DONE")
}

#[test]
fn core_starts_ready_with_clean_worker_environment_and_stops_cleanly() {
    std::env::set_var("JARVIS_CANARY_TOKEN", "must-not-reach-worker");
    let core = Core::start(cfg("start"), Gate::default()).unwrap();
    assert_eq!(core.state(), State::Ready);
    let h = core.health();
    let pid = h.worker_pid.expect("worker running");
    assert_eq!(
        h.worker_env_leaks,
        Some(0),
        "worker must not inherit JARVIS_* environment"
    );
    core.shutdown();
    assert_eq!(core.state(), State::Stopped);
    assert!(
        wait(3, || !alive(pid)),
        "worker process must be gone after shutdown"
    );
    core.shutdown(); // idempotent
}

#[test]
fn test_system_core_001_worker_kill_restarts_with_backoff_and_no_duplicate_effects() {
    let core = Core::start(cfg("kill"), Gate::default()).unwrap();
    let a = core.submit("1500", "key-a", 60_000).unwrap();
    assert!(
        wait(5, || core.health().inflight == 1),
        "task must be running"
    );
    let old = core.health().worker_pid.unwrap();
    let t0 = Instant::now();
    assert!(signal(old, "-9"));
    assert!(
        wait(10, || core.health().worker_pid.is_some_and(|p| p != old)),
        "worker must be restarted"
    );
    assert!(
        t0.elapsed() >= Duration::from_millis(250),
        "restart must wait for the backoff delay ({:?})",
        t0.elapsed()
    );
    assert!(
        wait(5, || core.state() == State::Ready),
        "health returns to READY"
    );
    let h = core.health();
    assert_eq!(
        (h.restarts, h.last_restart_delay_ms, h.quarantined),
        (1, Some(300), false)
    );
    // In-flight work is redelivered and completes; its effect is recorded exactly once.
    assert!(
        wait(15, || done(&core, &a)),
        "interrupted task must complete after restart"
    );
    assert_eq!(core.done_events(&a), 1);
    // The restarted worker is fully functional, and the same idempotency key does not re-run a task.
    let b = core.submit("100", "key-b", 60_000).unwrap();
    assert_eq!(core.submit("100", "key-b", 60_000).unwrap(), b);
    assert!(wait(5, || done(&core, &b)));
    assert_eq!((core.done_events(&a), core.done_events(&b)), (1, 1));
    core.shutdown();
}

#[test]
fn test_system_core_001_crash_loop_is_bounded_then_quarantined_while_core_stays_up() {
    let mut c = cfg("loop");
    c.max_consecutive_failures = 2;
    c.backoff_base_ms = 100;
    let core = Core::start(c, Gate::default()).unwrap();
    for _ in 0..2 {
        let old = core.health().worker_pid.unwrap();
        assert!(signal(old, "-9"));
        assert!(wait(10, || core
            .health()
            .worker_pid
            .is_some_and(|p| p != old)));
    }
    let last = core.health().worker_pid.unwrap();
    assert!(signal(last, "-9"));
    assert!(
        wait(10, || core.health().quarantined),
        "third consecutive failure must stop restarts"
    );
    assert_eq!(core.state(), State::Degraded);
    assert_eq!(core.health().worker_pid, None);
    assert_eq!(
        core.submit("10", "k", 1000).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(core.health().restarts, 3, "no restarts after quarantine");
    core.shutdown();
    assert_eq!(core.state(), State::Stopped);
}

#[test]
fn test_system_core_001_hung_worker_is_detected_by_health_check_and_restarted() {
    let marker = tmp("freeze-marker").join("once");
    let core = Core::start(cfg("freeze"), Gate::default()).unwrap();
    let id = core
        .submit(&format!("50 freeze:{}", marker.display()), "k", 60_000)
        .unwrap();
    assert!(
        wait(20, || done(&core, &id)),
        "task must finish after the hung worker is replaced"
    );
    assert!(
        core.health().restarts >= 1,
        "heartbeat timeout must have caused a restart"
    );
    assert_eq!(core.done_events(&id), 1);
    core.shutdown();
}

#[test]
fn duplicate_done_reports_do_not_duplicate_the_effect() {
    let core = Core::start(cfg("dup"), Gate::default()).unwrap();
    let id = core.submit("50 dup", "k", 60_000).unwrap();
    assert!(wait(5, || done(&core, &id) && core.health().duplicate_done == 1));
    assert_eq!(core.done_events(&id), 1);
    core.shutdown();
}

#[test]
fn test_system_core_003_saturated_queue_returns_resource_exhausted_without_crashing() {
    let mut c = cfg("sat");
    c.max_active = 1;
    c.max_queue = 3;
    let core = Core::start(c, Gate::default()).unwrap();
    let (mut ok, mut rejected) = (vec![], 0);
    for i in 0..30 {
        match core.submit("400", &format!("k{i}"), 60_000) {
            Ok(id) => ok.push(id),
            Err(e) => {
                assert_eq!(e.code, ErrorCode::ResourceExhausted);
                assert!(!e.trace_id.is_empty());
                rejected += 1;
            }
        }
    }
    assert!(
        ok.len() <= 4 && !ok.is_empty(),
        "accepted {} > active(1)+queue(3)",
        ok.len()
    );
    assert!(rejected >= 26);
    assert_eq!(
        core.state(),
        State::Ready,
        "overload must not degrade or crash the core"
    );
    assert!(
        wait(15, || ok.iter().all(|id| done(&core, id))),
        "every accepted task completes"
    );
    assert!(ok.iter().all(|id| core.done_events(id) == 1));
    assert!(
        core.submit("10", "after-drain", 60_000).is_ok(),
        "capacity returns after the queue drains"
    );
    core.shutdown();
}

#[test]
fn test_architecture_001_ui_and_worker_can_die_while_core_keeps_serving() {
    let dir = tmp("topo");
    let mut c = cfg("topo");
    c.data_dir = dir.join("data");
    let core = Core::start(c, Gate::default()).unwrap();
    let ipc = dir.join("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();

    // UI process submits a permitted background task over authenticated IPC, then is killed.
    let mut ui = Command::new(env!("CARGO_BIN_EXE_jarvis-ui-stub"))
        .arg(&ipc)
        .arg("800")
        .arg("ui-key")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let line = BufReader::new(ui.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    let id = line.strip_prefix("SUBMITTED OK ").expect(&line).to_string();
    ui.kill().unwrap();
    let _ = ui.wait();
    assert!(
        wait(10, || done(&core, &id)),
        "background task completes although the UI is gone"
    );
    assert_eq!(core.done_events(&id), 1);

    // Now the worker dies; the core stays reachable and recovers.
    let old = core.health().worker_pid.unwrap();
    assert!(signal(old, "-9"));
    let mut cl = jarvis_ipc::Client::connect(&ipc, "owner").unwrap();
    let pong = cl
        .call(&jarvis_ipc::request("p1", "owner", "ping", "", 5_000))
        .unwrap();
    assert_eq!(
        (pong.status.as_str(), pong.payload.as_slice()),
        ("OK", b"pong".as_slice())
    );
    let health = cl
        .call(&jarvis_ipc::request("h1", "owner", "get.health", "", 5_000))
        .unwrap();
    assert_eq!(health.status, "OK");
    assert!(wait(10, || core
        .health()
        .worker_pid
        .is_some_and(|p| p != old)));
    let mut req = jarvis_ipc::request("s1", "owner", "task.submit", "after-crash", 5_000);
    req.payload = b"100".to_vec();
    let resp = cl.call(&req).unwrap();
    assert_eq!(resp.status, "OK");
    let id2 = String::from_utf8(resp.payload).unwrap();
    assert!(wait(10, || done(&core, &id2)));
    svc.stop("owner");
    core.shutdown();
}

struct Recorder(Mutex<Vec<String>>);

impl Executor for Recorder {
    fn execute(&self, tool: &str, _arg: &str) -> Result<String, String> {
        self.0.lock().unwrap().push(tool.to_string());
        Ok("done".into())
    }
}

#[test]
fn test_architecture_002_worker_proposals_pass_only_through_the_core_gate() {
    let rec = Arc::new(Recorder(Mutex::new(vec![])));
    let gate = Gate::new(Arc::new(AllowList(vec!["tool.echo".into()])), rec.clone());
    let core = Core::start(cfg("gate"), gate).unwrap();
    let denied = core
        .submit("300 propose:tool.delete_files", "k1", 60_000)
        .unwrap();
    assert!(wait(10, || done(&core, &denied)));
    assert_eq!(
        core.done_result(&denied).as_deref(),
        Some("proposed:DENIED")
    );
    assert!(
        rec.0.lock().unwrap().is_empty(),
        "denied privileged tool must never execute"
    );
    let allowed = core.submit("300 propose:tool.echo", "k2", 60_000).unwrap();
    assert!(wait(10, || done(&core, &allowed)));
    assert_eq!(
        core.done_result(&allowed).as_deref(),
        Some("proposed:ALLOWED")
    );
    assert_eq!(
        rec.0.lock().unwrap().as_slice(),
        ["tool.echo"],
        "executed once, by the core"
    );
    core.shutdown();
}

#[test]
fn submit_validates_payload_and_key() {
    let core = Core::start(cfg("val"), Gate::default()).unwrap();
    assert_eq!(
        core.submit("10\nDONE x forged", "k", 1000)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        core.submit("10", "", 1000).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        core.task_state("nope").unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    core.shutdown();
}

#[cfg(unix)] // Windows has no SIGTERM; see docs/06-platforms/WINDOWS.md
#[test]
fn daemon_serves_ipc_and_exits_zero_on_sigterm() {
    let dir = tmp("daemon");
    let mut d = Command::new(env!("CARGO_BIN_EXE_jarvisd"))
        .args(["--data"])
        .arg(dir.join("data"))
        .arg("--worker")
        .arg(env!("CARGO_BIN_EXE_jarvis-worker"))
        .arg("--ipc")
        .arg(dir.join("ipc"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let line = BufReader::new(d.stdout.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    assert!(line.starts_with("READY state=READY"), "{line}");
    let mut cl = jarvis_ipc::Client::connect(&dir.join("ipc"), "owner").unwrap();
    assert_eq!(
        cl.call(&jarvis_ipc::request("p", "owner", "ping", "", 5_000))
            .unwrap()
            .payload,
        b"pong"
    );
    drop(cl);
    assert!(signal(d.id(), "-TERM"));
    let t = Instant::now();
    let status = loop {
        if let Some(s) = d.try_wait().unwrap() {
            break s;
        }
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "daemon did not exit on SIGTERM"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(status.success(), "graceful shutdown exits 0: {status:?}");
}

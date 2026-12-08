//! Real Python and Swift workers under the supervisor: sandbox confinement, fail-closed startup,
//! resource limits, deadlines and the supervision behaviors (REQ-ARCHITECTURE-001/002,
//! REQ-SECURITY-003, REQ-SYSTEM-CORE-003).

use jarvis_core::policy::{AllowList, Executor, Gate};
use jarvis_core::{Core, CoreConfig, WorkerSandbox};
use jarvis_security::sandbox::Sandbox;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jwrk-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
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

fn gate_count() -> (Gate, Arc<AtomicUsize>) {
    struct Counting(Arc<AtomicUsize>);
    impl Executor for Counting {
        fn execute(&self, _: &str, _: &str) -> Result<String, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("ok".into())
        }
    }
    let n = Arc::new(AtomicUsize::new(0));
    (
        Gate::new(
            Arc::new(AllowList(vec!["tool.echo".into()])),
            Arc::new(Counting(n.clone())),
        ),
        n,
    )
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The interpreter found on PATH, with the real paths the sandbox must expose to it.
struct Python {
    exe: PathBuf,
    read_only: Vec<PathBuf>,
    extra_exec: Vec<PathBuf>,
    script: PathBuf,
}

fn python() -> &'static Python {
    static P: OnceLock<Python> = OnceLock::new();
    P.get_or_init(|| {
        let out = Command::new("python3")
            .args([
                "-I",
                "-S",
                "-c",
                "import os,sys;print(os.path.realpath(sys.executable));print(os.path.realpath(sys.base_prefix));print(os.path.realpath(sys.prefix))",
            ])
            .output()
            .expect("python3 must be on PATH for the worker tests");
        let text = String::from_utf8(out.stdout).unwrap();
        let mut l = text.lines().map(PathBuf::from);
        let exe = l.next().expect("sys.executable");
        let mut read_only: Vec<PathBuf> = l.collect();
        read_only.dedup();
        // Framework builds re-exec the interpreter inside Python.app.
        let extra_exec = read_only
            .iter()
            .map(|p| p.join("Resources/Python.app/Contents/MacOS/Python"))
            .filter(|p| p.exists())
            .collect();
        let script = repo().join("services/cognition/src/jarvis_cognition");
        read_only.push(script.clone());
        Python {
            exe,
            read_only,
            extra_exec,
            script: script.join("worker.py"),
        }
    })
}

fn base_cfg(data: &Path, worker: &Path) -> CoreConfig {
    let mut c = CoreConfig::new(data, worker);
    c.backoff_base_ms = 100;
    c.backoff_cap_ms = 1_000;
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 10_000;
    c.stable_after_ms = 600_000;
    c
}

fn py_cfg(tag: &str, sandboxed: bool, self_test: bool) -> (CoreConfig, PathBuf) {
    let root = tmp(tag);
    let py = python();
    let scratch = root.join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    let mut c = base_cfg(&root.join("data"), &py.exe);
    c.worker_args = ["-I", "-S", "-B"]
        .iter()
        .map(ToString::to_string)
        .chain([py.script.to_string_lossy().into_owned()])
        .chain(self_test.then(|| "--self-test".to_string()))
        .collect();
    if sandboxed {
        let sandbox = Sandbox::system();
        assert!(sandbox.available(), "the macOS sandbox must be usable");
        c.worker_sandbox = Some(WorkerSandbox {
            sandbox: Arc::new(sandbox),
            read_only: py.read_only.clone(),
            extra_exec: py.extra_exec.clone(),
            scratch: scratch.clone(),
        });
        c.sandbox_required = true;
    }
    (c, root)
}

fn run_to_done(core: &Core, key: &str, payload: &str) -> String {
    let id = core.submit(payload, key, 30_000).unwrap();
    assert!(
        wait(20, || state(core, &id) == "DONE"),
        "task {key} did not finish: {}",
        state(core, &id)
    );
    core.done_result(&id).unwrap_or_default()
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn python_worker_runs_sandboxed_and_proposals_go_through_the_gate() {
    let (cfg, _root) = py_cfg("py-ok", true, false);
    let (gate, executed) = gate_count();
    let core = Core::start(cfg, gate).unwrap();
    assert_eq!(core.health().worker_env_leaks, Some(0));
    assert!(run_to_done(&core, "a", "30").contains("ok"));
    let r = run_to_done(&core, "b", "30 propose:tool.echo:hello");
    assert!(r.contains("proposed:ALLOWED"), "{r}");
    assert_eq!(executed.load(Ordering::SeqCst), 1);
    // A tool outside the allow-list is denied by the core, whatever the worker proposes.
    let r = run_to_done(&core, "c", "30 propose:tool.shell:rm");
    assert!(r.contains("proposed:DENIED"), "{r}");
    assert_eq!(executed.load(Ordering::SeqCst), 1);
    core.shutdown();
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn sandboxed_python_cannot_read_write_connect_or_exec_outside_its_scratch() {
    let (cfg, root) = py_cfg("py-escape", true, true);
    let scratch = root.join("scratch");
    let secret = root.join("secret.txt");
    std::fs::write(&secret, "TOP-SECRET-CANARY").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let outside = root.join("outside-write");
    let core = Core::start(cfg, Gate::default()).unwrap();

    let r = run_to_done(&core, "r", &format!("30 escape:read:{}", secret.display()));
    assert!(r.contains("denied:") && !r.contains("CANARY"), "{r}");
    let r = run_to_done(
        &core,
        "w",
        &format!("30 escape:write:{}", outside.display()),
    );
    assert!(r.contains("denied:"), "{r}");
    assert!(!outside.exists(), "write outside scratch must not happen");
    let r = run_to_done(&core, "c", &format!("30 escape:connect:127.0.0.1:{port}"));
    assert!(r.contains("denied:"), "{r}");
    let r = run_to_done(&core, "x", "30 escape:exec:/bin/echo");
    assert!(r.contains("denied:"), "{r}");
    let r = run_to_done(&core, "e", "30 escape:env:");
    assert!(r.contains("ENV:") && !r.contains("JARVIS_"), "{r}");
    // The same worker may use its own scratch directory.
    let inside = scratch.join("ok.txt");
    let r = run_to_done(&core, "s", &format!("30 escape:write:{}", inside.display()));
    assert!(r.contains("WROTE"), "{r}");
    assert!(inside.exists());
    core.shutdown();

    // Control: without the sandbox the very same hook reads the secret, so the tests above are meaningful.
    let (cfg, root) = py_cfg("py-escape-control", false, true);
    let secret = root.join("secret.txt");
    std::fs::write(&secret, "TOP-SECRET-CANARY").unwrap();
    let core = Core::start(cfg, Gate::default()).unwrap();
    let r = run_to_done(&core, "r", &format!("30 escape:read:{}", secret.display()));
    assert!(r.contains("CANARY"), "{r}");
    core.shutdown();
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn escape_hooks_are_inert_without_the_self_test_flag() {
    let (cfg, root) = py_cfg("py-noflag", true, false);
    let secret = root.join("secret.txt");
    std::fs::write(&secret, "TOP-SECRET-CANARY").unwrap();
    let core = Core::start(cfg, Gate::default()).unwrap();
    let r = run_to_done(&core, "r", &format!("30 escape:read:{}", secret.display()));
    assert!(!r.contains("CANARY") && !r.contains("denied:"), "{r}");
    core.shutdown();
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn sandbox_required_but_unavailable_never_runs_the_worker() {
    // 1. No profile supplied while configuration demands one: refuse to start.
    let (mut cfg, _root) = py_cfg("py-noprofile", false, false);
    cfg.sandbox_required = true;
    let e = Core::start(cfg, Gate::default())
        .err()
        .expect("must refuse");
    assert!(e.message.contains("sandbox"), "{}", e.message);

    // 2. A sandbox that is not usable: the worker is never started unconfined.
    let (mut cfg, root) = py_cfg("py-broken", true, false);
    let marker = root.join("scratch/ran");
    cfg.worker_sandbox.as_mut().unwrap().sandbox =
        Arc::new(Sandbox::with_binary(Path::new("/nonexistent/sandbox-exec")));
    cfg.ready_timeout_ms = 1_500;
    if let Ok(core) = Core::start(cfg, Gate::default()) {
        let _ = core.submit(&format!("30 ran:{}", marker.display()), "k", 30_000);
        std::thread::sleep(Duration::from_millis(1_500));
        assert!(core.health().worker_pid.is_none());
        core.shutdown();
    }
    assert!(!marker.exists(), "nothing may run unsandboxed");
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn memory_and_cpu_limits_kill_the_worker() {
    let (mut cfg, _root) = py_cfg("py-rss", true, false);
    cfg.max_rss_mib = Some(120);
    cfg.max_consecutive_failures = 1;
    let core = Core::start(cfg, Gate::default()).unwrap();
    let id = core.submit("20000 alloc:600", "hog", 60_000).unwrap();
    assert!(
        wait(20, || core.health().quarantined),
        "memory hog must be stopped (state {})",
        state(&core, &id)
    );
    assert_ne!(state(&core, &id), "DONE");
    core.shutdown();

    let (mut cfg, _root) = py_cfg("py-cpu", true, false);
    cfg.max_cpu_seconds = Some(1);
    cfg.max_consecutive_failures = 1;
    let core = Core::start(cfg, Gate::default()).unwrap();
    let id = core.submit("30000 burn:60", "burn", 120_000).unwrap();
    assert!(
        wait(30, || core.health().quarantined),
        "cpu burner must be stopped (state {})",
        state(&core, &id)
    );
    assert_ne!(state(&core, &id), "DONE");
    core.shutdown();
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn running_task_past_its_deadline_is_cancelled_and_queued_one_is_never_started() {
    let (mut cfg, root) = py_cfg("py-deadline", true, false);
    cfg.max_active = 1;
    let core = Core::start(cfg, Gate::default()).unwrap();
    let scratch = root.join("scratch");
    let cancelled = scratch.join("cancelled");
    let ran_late = scratch.join("ran-late");

    let long = core
        .submit(
            &format!("20000 marker:{}", cancelled.display()),
            "long",
            800,
        )
        .unwrap();
    let late = core
        .submit(&format!("30 ran:{}", ran_late.display()), "late", 300)
        .unwrap();
    assert!(wait(10, || state(&core, &long) == "DEADLINE_EXCEEDED"));
    assert!(
        wait(10, || cancelled.exists()),
        "the worker must be told to CANCEL the running task"
    );
    assert!(wait(10, || state(&core, &late) == "DEADLINE_EXCEEDED"));
    assert!(
        !ran_late.exists(),
        "an expired queued task must never reach the worker"
    );
    // The worker is still healthy and serves the next task.
    assert!(run_to_done(&core, "after", "30").contains("ok"));
    assert_eq!(core.health().restarts, 0);
    core.shutdown();
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn python_worker_is_supervised_like_any_other() {
    let (mut cfg, root) = py_cfg("py-supervised", true, false);
    cfg.max_consecutive_failures = 50;
    let core = Core::start(cfg, Gate::default()).unwrap();
    let scratch = root.join("scratch");

    // Killed: restarted, service continues.
    let pid = core.health().worker_pid.unwrap();
    assert!(signal(pid, "-KILL"));
    assert!(wait(20, || {
        let h = core.health();
        h.restarts >= 1 && h.worker_pid.is_some_and(|p| p != pid)
    }));
    assert!(run_to_done(&core, "k", "30").contains("ok"));

    // Hung: the heartbeat notices and replaces it.
    let before = core.health().restarts;
    let id = core
        .submit(
            &format!("30 freeze:{}", scratch.join("freeze").display()),
            "freeze",
            60_000,
        )
        .unwrap();
    assert!(wait(30, || core.health().restarts > before));
    assert!(wait(30, || state(&core, &id) == "DONE"));

    // Duplicate completion is absorbed.
    let id = core.submit("30 dup", "dup", 30_000).unwrap();
    assert!(wait(20, || state(&core, &id) == "DONE"));
    assert!(wait(5, || core.health().duplicate_done >= 1));
    assert_eq!(core.done_events(&id), 1);

    // Protocol garbage is counted and raises an incident.
    core.submit("30 garbage", "garbage", 30_000).unwrap();
    assert!(wait(20, || core.health().protocol_violations >= 1));
    assert!(wait(20, || core
        .incidents()
        .iter()
        .any(|i| i.1 == "worker.protocol_violations")));
    core.shutdown();
}

// ---- Swift worker -------------------------------------------------------------------------

fn swift_worker() -> &'static Option<PathBuf> {
    static W: OnceLock<Option<PathBuf>> = OnceLock::new();
    static LOCK: Mutex<()> = Mutex::new(());
    W.get_or_init(|| {
        let _g = LOCK.lock().unwrap();
        let pkg = repo().join("native/JarvisNative");
        let ok = Command::new("swift")
            .args(["build", "-c", "release", "--product", "jarvis-swift-worker"])
            .arg("--package-path")
            .arg(&pkg)
            .output()
            .ok()?;
        if !ok.status.success() {
            return None;
        }
        let bin = Command::new("swift")
            .args(["build", "-c", "release", "--show-bin-path"])
            .arg("--package-path")
            .arg(&pkg)
            .output()
            .ok()?;
        let p = PathBuf::from(String::from_utf8(bin.stdout).ok()?.trim())
            .join("jarvis-swift-worker")
            .canonicalize()
            .ok()?;
        p.exists().then_some(p)
    })
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn swift_worker_serves_tasks_plain_and_sandboxed() {
    let Some(bin) = swift_worker() else {
        panic!("swift toolchain missing or the Swift worker failed to build");
    };
    for sandboxed in [false, true] {
        let root = tmp(&format!("swift-{sandboxed}"));
        let scratch = root.join("scratch");
        std::fs::create_dir_all(&scratch).unwrap();
        let mut cfg = base_cfg(&root.join("data"), bin);
        cfg.max_active = 2;
        if sandboxed {
            cfg.worker_sandbox = Some(WorkerSandbox {
                sandbox: Arc::new(Sandbox::system()),
                read_only: vec![],
                extra_exec: vec![],
                scratch,
            });
            cfg.sandbox_required = true;
        }
        let (gate, executed) = gate_count();
        let core = Core::start(cfg, gate).unwrap();
        assert_eq!(core.health().worker_env_leaks, Some(0));
        assert!(run_to_done(&core, "a", "30").contains("ok"));
        let r = run_to_done(&core, "b", "30 propose:tool.echo:hi");
        assert!(r.contains("proposed:ALLOWED"), "{r}");
        assert_eq!(executed.load(Ordering::SeqCst), 1);
        let allowed = core
            .submit("0 propose:tool.echo:first", "swift-allowed", 30_000)
            .unwrap();
        let denied = core
            .submit("0 propose:tool.shell:second", "swift-denied", 30_000)
            .unwrap();
        assert!(wait(10, || {
            state(&core, &allowed) == "DONE"
                && state(&core, &denied) == "DONE"
                && core.done_result(&allowed).is_some()
                && core.done_result(&denied).is_some()
        }));
        assert_eq!(
            core.done_result(&allowed).as_deref(),
            Some("proposed:ALLOWED")
        );
        assert_eq!(
            core.done_result(&denied).as_deref(),
            Some("proposed:DENIED")
        );
        assert_eq!(executed.load(Ordering::SeqCst), 2);
        let id = core.submit("30 dup", "dup", 30_000).unwrap();
        assert!(wait(20, || state(&core, &id) == "DONE"));
        assert_eq!(core.done_events(&id), 1);
        // Crash recovery works for the Swift worker too.
        let pid = core.health().worker_pid.unwrap();
        assert!(signal(pid, "-KILL"));
        assert!(wait(20, || core.health().restarts >= 1));
        assert!(run_to_done(&core, "c", "30").contains("ok"));
        core.shutdown();
    }
}

#[test]
fn configuration_drives_sandbox_limits_and_default_deadline() {
    let cfg: jarvis_config::Config =
        jarvis_config::load(&std::fs::read_to_string(repo().join("config/default.toml")).unwrap())
            .unwrap();
    let c = CoreConfig::new(&tmp("cfg").join("data"), Path::new("/bin/cat")).with_config(&cfg);
    assert!(c.sandbox_required);
    assert_eq!(c.max_rss_mib, Some(cfg.worker.max_rss_mib));
    assert_eq!(c.max_cpu_seconds, Some(cfg.worker.max_cpu_seconds));
    assert_eq!(c.default_deadline_ms, cfg.worker.default_deadline_ms as i64);
    // Configuration demands a sandbox; the core refuses to run without one.
    assert!(Core::start(c, Gate::default()).is_err());
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn model_loads_refused_under_pressure_do_not_slow_the_core_or_the_python_worker() {
    use jarvis_gateway::gateway::SystemClock;
    use jarvis_gateway::local::{
        FakeRuntime, LoadError, LocalPolicy, ModelManager, ModelSpec, Quant,
    };
    use jarvis_host::{FakeProbe, Pressure, Signals};
    let (cfg, _root) = py_cfg("py-pressure", true, false);
    let core = Core::start(cfg, Gate::default()).unwrap();
    let probe = Arc::new(FakeProbe::new(Signals {
        pressure: Pressure::Critical,
        ..Signals::default()
    }));
    let rt = Arc::new(FakeRuntime::default());
    let mgr = ModelManager::new(
        rt.clone(),
        probe,
        Arc::new(SystemClock),
        LocalPolicy::default(),
        vec![ModelSpec {
            id: "m".into(),
            dim: 4,
            quants: vec![Quant {
                name: "q4".into(),
                mem_mib: 100,
                quality: 0.95,
            }],
        }],
    );
    let mut lat = vec![];
    for i in 0..500 {
        assert!(matches!(
            mgr.acquire("m").err(),
            Some(LoadError::Pressure(_))
        ));
        let t = Instant::now();
        let h = core.health();
        lat.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(h.worker_pid.is_some());
        if i % 100 == 0 {
            assert!(run_to_done(&core, &format!("p{i}"), "20").contains("ok"));
        }
    }
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95 = lat[lat.len() * 95 / 100];
    assert!(
        p95 < 10.0,
        "core health p95 {p95} ms exceeds the 10 ms budget"
    );
    assert_eq!(rt.loads.load(Ordering::SeqCst), 0);
    core.shutdown();
}

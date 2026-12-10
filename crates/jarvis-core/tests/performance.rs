//! Adaptive throttling and responsiveness under stress (REQ-PERFORMANCE-001). Host signals are
//! injected (a real memory-pressure event would risk the machine running the tests); the real
//! readers are covered by `jarvis-host` and the benchmark harness.

use jarvis_contracts::ErrorCode;
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig, Priority, State};
use jarvis_host::{FakeProbe, Level, Pressure, Signals, Thermal, Throttle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// These tests measure time and one of them saturates the machine on purpose. Run in parallel they
/// disturb each other (an interactive task measured at 481 ms, against a 450 ms limit, while the stress
/// test was running), so each holds this lock for its whole run. No threshold is changed.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn exclusive() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jperf-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg(data: &Path, fake: &Arc<FakeProbe>) -> CoreConfig {
    let mut c = CoreConfig::new(data, &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.max_active = 2;
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 5_000; // not under test here: avoid environmental flakes
    c.ready_timeout_ms = 3_000;
    c.sample_interval_ms = 40;
    c.throttle = Throttle {
        hysteresis_samples: 2,
        ..Throttle::default()
    };
    c.probe = fake.clone();
    c
}

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn done(core: &Core, id: &str) -> bool {
    core.task_state(id).is_ok_and(|s| s == "DONE")
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[((v.len() as f64 - 1.0) * p).round() as usize]
}

fn pressure(p: Pressure) -> impl FnOnce(&mut Signals) {
    move |s| s.pressure = p
}

#[test]
fn test_performance_001_pressure_pauses_background_work_while_interactive_work_flows() {
    let _one = exclusive();
    let fake = Arc::new(FakeProbe::default());
    let core = Core::start(cfg(&tmp("pause").join("data"), &fake), Gate::default()).unwrap();
    // A rare worker start hiccup before the test begins is not what is under test: baseline it.
    let base_restarts = core.health().restarts;
    // Calm host: background work runs normally.
    let calm: Vec<_> = (0..2)
        .map(|i| {
            core.submit_background("200", &format!("calm{i}"), 60_000)
                .unwrap()
        })
        .collect();
    assert!(wait(10, || calm.iter().all(|id| done(&core, id))));
    assert_eq!(core.health().level, Level::Normal);
    // Critical memory pressure: the governor pauses background dispatch.
    fake.update(pressure(Pressure::Critical));
    assert!(
        wait(2, || core.health().level == Level::Paused),
        "level must reach PAUSED within a few samples"
    );
    let held: Vec<_> = (0..3)
        .map(|i| {
            core.submit_background("100", &format!("held{i}"), 60_000)
                .unwrap()
        })
        .collect();
    // Interactive work is still served promptly while paused.
    let t = Instant::now();
    let interactive = core.submit("100", "interactive", 60_000).unwrap();
    assert!(
        wait(5, || done(&core, &interactive)),
        "interactive work must keep flowing under pressure"
    );
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "interactive latency {:?}",
        t.elapsed()
    );
    std::thread::sleep(Duration::from_millis(800));
    for id in &held {
        assert_eq!(
            core.task_state(id).unwrap(),
            "QUEUED",
            "background work must wait while paused"
        );
    }
    assert_eq!(core.health().background_inflight, 0);
    // Pressure subsides: hysteresis, then everything held completes exactly once.
    fake.set(Signals::default());
    assert!(wait(5, || core.health().level == Level::Normal));
    assert!(wait(10, || held.iter().all(|id| done(&core, id))));
    assert!(held
        .iter()
        .chain([&interactive])
        .all(|id| core.done_events(id) == 1));
    let h = core.health();
    assert_eq!(
        (h.restarts, core.state()),
        (base_restarts, State::Ready),
        "throttling must never crash or restart the worker"
    );
    assert!(h.level_changes >= 2);
    core.shutdown();
}

#[test]
fn test_performance_001_swap_growth_triggers_throttling_quickly_and_clears() {
    let _one = exclusive();
    let fake = Arc::new(FakeProbe::default());
    let core = Core::start(cfg(&tmp("swap").join("data"), &fake), Gate::default()).unwrap();
    let t = Instant::now();
    fake.update(|s| s.swap_used_mib = 4096); // above the 2048 MiB limit
    assert!(wait(2, || core.health().level == Level::Paused));
    let reaction = t.elapsed();
    assert!(
        reaction < Duration::from_millis(600),
        "reaction time {reaction:?} (sample interval 40 ms)"
    );
    assert_eq!(core.health().signals.map(|s| s.swap_used_mib), Some(4096));
    fake.update(|s| s.swap_used_mib = 100);
    assert!(wait(3, || core.health().level == Level::Normal));
    // Thermal state works the same way.
    fake.update(|s| s.thermal = Thermal::Serious);
    assert!(wait(2, || core.health().level == Level::Paused));
    fake.update(|s| s.thermal = Thermal::Nominal);
    assert!(wait(3, || core.health().level == Level::Normal));
    core.shutdown();
}

#[test]
fn reduced_level_keeps_a_slot_for_interactive_work() {
    let _one = exclusive();
    let fake = Arc::new(FakeProbe::default());
    let core = Core::start(cfg(&tmp("reduced").join("data"), &fake), Gate::default()).unwrap();
    fake.update(pressure(Pressure::Warn));
    assert!(wait(2, || core.health().level == Level::Reduced));
    let bg: Vec<_> = (0..3)
        .map(|i| {
            core.submit_background("2000", &format!("bg{i}"), 60_000)
                .unwrap()
        })
        .collect();
    assert!(wait(3, || core.health().background_inflight == 1));
    let t = Instant::now();
    let interactive = core.submit("50", "ui", 60_000).unwrap();
    let mut max_bg = 0;
    while !done(&core, &interactive) && t.elapsed() < Duration::from_secs(5) {
        max_bg = max_bg.max(core.health().background_inflight);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Background tasks last 2 s each: finishing well inside one of them (and before the first one) is only
    // possible if the interactive task did not wait for a slot, whatever the load on the machine.
    assert!(done(&core, &interactive));
    assert!(
        !done(&core, &bg[0]),
        "the interactive task must finish before the background task already running"
    );
    assert!(
        // Waiting for a slot would cost the whole 2 s background task; 1.9 s leaves a loaded CI machine room
        // for a 50 ms task while still failing if the task queued behind it (the check above is the exact one).
        t.elapsed() < Duration::from_millis(1_900),
        "interactive work must not queue behind background work: {:?}",
        t.elapsed()
    );
    for _ in 0..80 {
        max_bg = max_bg.max(core.health().background_inflight);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        max_bg <= 1,
        "at most one background task at REDUCED, saw {max_bg}"
    );
    assert!(wait(40, || bg.iter().all(|id| done(&core, id))));
    core.shutdown();
}

#[test]
fn test_performance_001_the_core_stays_responsive_while_stressed() {
    let _one = exclusive();
    let dir = tmp("ui");
    let fake = Arc::new(FakeProbe::default());
    let core = Core::start(cfg(&dir.join("data"), &fake), Gate::default()).unwrap();
    let base_restarts = core.health().restarts;
    let ipc = dir.join("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    // A UI-like client pings every 5 ms and records round-trip times.
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let pinger = {
        let (stop, ipc) = (stop.clone(), ipc.clone());
        std::thread::spawn(move || {
            let mut c = jarvis_ipc::Client::connect(&ipc, "owner").unwrap();
            let (mut rtts, mut errors, mut i) = (Vec::new(), 0, 0u64);
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                i += 1;
                let t = Instant::now();
                match c.call(&jarvis_ipc::request(
                    &format!("p{i}"),
                    "owner",
                    "ping",
                    "",
                    5_000,
                )) {
                    Ok(r) if r.status == "OK" => rtts.push(t.elapsed().as_secs_f64() * 1000.0),
                    _ => errors += 1,
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            (rtts, errors)
        })
    };
    // Stress: flood both queues, flip memory pressure and swap, interleave interactive work.
    let (mut accepted, mut rejected, t0, mut n) = (Vec::new(), 0usize, Instant::now(), 0u64);
    let mut flip = Instant::now();
    let mut critical = false;
    // Flood for at least 3 s, and on a slow machine (a loaded Windows runner submits far fewer
    // jobs per second) keep going, up to 30 s, until admission control has really been saturated.
    while t0.elapsed() < Duration::from_secs(3)
        || (rejected == 0 && t0.elapsed() < Duration::from_secs(30))
    {
        n += 1;
        let r = if n % 5 == 0 {
            core.submit("30", &format!("i{n}"), 60_000)
        } else {
            core.submit_background("60", &format!("b{n}"), 60_000)
        };
        match r {
            Ok(id) => accepted.push(id),
            Err(e) => {
                assert_eq!(
                    e.code,
                    ErrorCode::ResourceExhausted,
                    "overload must be reported, not crash"
                );
                rejected += 1;
            }
        }
        if flip.elapsed() > Duration::from_millis(150) {
            critical = !critical;
            fake.update(|s| {
                s.pressure = if critical {
                    Pressure::Critical
                } else {
                    Pressure::Normal
                };
                s.swap_used_mib = if critical { 3000 } else { 0 };
            });
            flip = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let (mut rtts, errors) = pinger.join().unwrap();
    let (p50, p95, p99, max) = (
        pct(&mut rtts, 0.5),
        pct(&mut rtts, 0.95),
        pct(&mut rtts, 0.99),
        rtts.iter().cloned().fold(0.0, f64::max),
    );
    eprintln!("STRESS ping rtt over {} samples: p50={p50:.2}ms p95={p95:.2}ms p99={p99:.2}ms max={max:.2}ms; submitted={}, rejected={rejected}", rtts.len(), accepted.len() + rejected);
    assert!(
        rtts.len() > 50 && errors == 0,
        "{} samples, {errors} errors",
        rtts.len()
    );
    assert!(
        p95 < 100.0 && p99 < 250.0 && max < 1_000.0,
        "UI-facing latency p95={p95} p99={p99} max={max}"
    );
    assert!(
        rejected > 0,
        "the stress must actually saturate admission control"
    );
    assert_eq!(
        core.health().restarts,
        base_restarts,
        "stress must not crash the worker"
    );
    // Calm again: everything accepted completes exactly once.
    fake.set(Signals::default());
    assert!(
        wait(60, || accepted.iter().all(|id| done(&core, id))),
        "all accepted work must finish after the stress"
    );
    assert!(accepted.iter().all(|id| core.done_events(id) == 1));
    assert_eq!(core.state(), State::Ready);
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn background_priority_survives_a_core_restart() {
    let _one = exclusive();
    let dir = tmp("prio");
    let s = jarvis_store::Store::open(&dir.join("jarvis.db")).unwrap();
    let sess = s.create_session("core").unwrap();
    s.write(|tx| {
        for (id, prio) in [("t-bg", "BACKGROUND"), ("t-ui", "INTERACTIVE")] {
            tx.execute("INSERT INTO tasks(id, session_id, state, revision, deadline, priority) VALUES (?1, ?2, 'RUNNING', 1, 1, ?3)", (id, &sess, prio))?;
            jarvis_store::events::publish_in(tx, id, "task.queued", b"10")?;
        }
        Ok(())
    })
    .unwrap();
    let (tasks, rep) = jarvis_core::recovery::reconcile(&s).unwrap();
    assert_eq!(rep.replay, 2);
    let prio = |id: &str| tasks.iter().find(|t| t.id == id).unwrap().priority;
    assert_eq!(
        (prio("t-bg"), prio("t-ui")),
        (Priority::Background, Priority::Interactive)
    );
}

#[test]
fn the_shipped_profile_configures_the_core() {
    let _one = exclusive();
    let text = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/profiles/macos-16gb.toml"),
    )
    .unwrap();
    let p = jarvis_config::load_profile(&text).unwrap();
    let c = CoreConfig::new(&tmp("profile").join("data"), Path::new("/bin/true")).with_profile(&p);
    assert_eq!((c.max_active, c.sample_interval_ms), (2, 1000));
    assert_eq!(
        (
            c.throttle.swap_limit_mib,
            c.throttle.hysteresis_samples,
            c.throttle.low_battery_percent
        ),
        (2048, 3, 20)
    );
    assert!(c.throttle.pause_on_pressure && c.throttle.pause_on_thermal);
}

#[test]
fn the_host_report_gives_ram_use_from_the_probe_and_load_fields_that_are_numbers_or_null() {
    let _one = exclusive();
    let fake = Arc::new(FakeProbe::default());
    let core = Core::start(cfg(&tmp("hostrep").join("data"), &fake), Gate::default()).unwrap();
    fake.update(|s| s.mem_available_percent = Some(54));
    assert!(wait(2, || core
        .health()
        .signals
        .and_then(|s| s.mem_available_percent)
        == Some(54)));
    let h = jarvis_core::api::host(&core);
    assert_eq!(h["ram_used_percent"], serde_json::json!(46));
    for k in ["cpu_percent", "ssd_used_percent", "gpu_percent"] {
        assert!(
            h[k].is_null() || h[k].as_u64().is_some_and(|n| n <= 100),
            "{k} must be a percentage or null: {}",
            h[k]
        );
    }
    core.shutdown();
}

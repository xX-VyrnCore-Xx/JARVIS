//! Benchmark harness (REQ-PERFORMANCE-002). Measures the real core with a real worker process and
//! the real host probe, then prints `key=value` lines that `jarvis-check perf` compares with the
//! profile budgets. Synthetic work only; no models, no network.
//!
//! usage: jarvis-bench --worker PATH [--worker-args "A B"] [--profile FILE] [--tasks N] [--seconds S] [--out FILE]

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_host::{rss_kib, total_memory_bytes, Probe, SystemProbe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1).cloned())
}

fn pct(v: &mut [f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    v[((v.len() as f64 - 1.0) * p).round() as usize]
}

fn mib(kib: u64) -> f64 {
    kib as f64 / 1024.0
}

fn sh(cmd: &str, args: &[&str]) -> String {
    std::process::Command::new(cmd)
        .args(args)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

fn main() {
    let Some(worker) = arg("--worker") else {
        eprintln!("usage: jarvis-bench --worker PATH [--worker-args \"A B\"] [--profile FILE] [--tasks N] [--seconds S] [--out FILE]");
        std::process::exit(2);
    };
    let tasks: usize = arg("--tasks").and_then(|v| v.parse().ok()).unwrap_or(300);
    let seconds: u64 = arg("--seconds").and_then(|v| v.parse().ok()).unwrap_or(5);
    let profile_path = arg("--profile").unwrap_or_else(|| "config/profiles/macos-16gb.toml".into());
    let profile = std::fs::read_to_string(&profile_path)
        .ok()
        .and_then(|t| jarvis_config::load_profile(&t).ok());
    let mut lines: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, v: String| {
        println!("{k}={v}");
        lines.push((k.to_string(), v));
    };

    put("host_model", sh("/usr/sbin/sysctl", &["-n", "hw.model"]));
    put("host_cpus", sh("/usr/sbin/sysctl", &["-n", "hw.ncpu"]));
    put(
        "host_memory_mib",
        format!("{}", total_memory_bytes().unwrap_or(0) / (1 << 20)),
    );
    put("host_os", sh("/usr/bin/sw_vers", &["-productVersion"]));
    put("profile", profile_path.clone());
    let before = SystemProbe.read();

    let dir = std::env::temp_dir().join(format!("jarvis-bench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut cfg = CoreConfig::new(&dir.join("data"), &PathBuf::from(worker));
    if let Some(p) = &profile {
        cfg = cfg.with_profile(p);
    }
    if let Some(a) = arg("--worker-args") {
        cfg.worker_args = a.split_whitespace().map(str::to_string).collect();
    }
    put("worker_args", cfg.worker_args.join(" "));
    let rss_start = rss_kib(std::process::id()).unwrap_or(0);
    let core = Core::start(cfg, Gate::default()).expect("core must start");
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").expect("ipc");
    let worker_pid = core.health().worker_pid.expect("worker running");
    put("core_rss_start_mib", format!("{:.1}", mib(rss_start)));
    put(
        "core_rss_idle_mib",
        format!("{:.1}", mib(rss_kib(std::process::id()).unwrap_or(0))),
    );
    put(
        "worker_rss_idle_mib",
        format!("{:.1}", mib(rss_kib(worker_pid).unwrap_or(0))),
    );

    // UI-like pinger over IPC for the whole run.
    let stop = Arc::new(AtomicBool::new(false));
    let ping_us = Arc::new(std::sync::Mutex::new(Vec::<f64>::new()));
    let pinger = {
        let (stop, ping_us, ipc) = (stop.clone(), ping_us.clone(), dir.join("ipc"));
        std::thread::spawn(move || {
            let mut c = jarvis_ipc::Client::connect(&ipc, "owner").expect("client");
            let n = AtomicU64::new(0);
            while !stop.load(Ordering::SeqCst) {
                let id = format!("b{}", n.fetch_add(1, Ordering::SeqCst));
                let t = Instant::now();
                if c.call(&jarvis_ipc::request(&id, "owner", "ping", "", 5_000))
                    .is_ok()
                {
                    ping_us
                        .lock()
                        .unwrap()
                        .push(t.elapsed().as_secs_f64() * 1000.0);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        })
    };

    // Phase A (paced): below capacity, interactive priority: the latency a person waiting would see.
    let paced: Vec<String> = (0..120)
        .filter_map(|i| {
            let id = core.submit("20", &format!("paced-{i}"), 60_000).ok();
            std::thread::sleep(Duration::from_millis(25));
            id
        })
        .collect();
    let wait_done = |ids: &[String]| {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(60)
            && !ids
                .iter()
                .all(|id| core.task_state(id).is_ok_and(|s| s == "DONE"))
        {
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait_done(&paced);
    let latency_of = |ids: &[String]| -> Vec<f64> {
        ids.iter()
            .filter_map(|id| {
                core.store()
                    .read(|c| c.query_row("SELECT (SELECT created_at FROM events WHERE aggregate_id=?1 AND kind='task.done') - (SELECT created_at FROM events WHERE aggregate_id=?1 AND kind='task.queued')", [id], |r| r.get::<_, i64>(0)))
                    .ok()
                    .map(|v| v as f64)
            })
            .collect()
    };
    let mut paced_lat = latency_of(&paced);
    put("paced_tasks", format!("{}", paced_lat.len()));
    put("paced_p50_ms", format!("{:.1}", pct(&mut paced_lat, 0.5)));
    put("paced_p95_ms", format!("{:.1}", pct(&mut paced_lat, 0.95)));
    put("paced_p99_ms", format!("{:.1}", pct(&mut paced_lat, 0.99)));

    // Phase B (saturated): the queue is kept full; peak RSS sampled alongside.
    let (mut ids, mut rejected) = (Vec::new(), 0u64);
    let (mut peak_core, mut peak_worker) = (0u64, 0u64);
    let t0 = Instant::now();
    let mut i = 0usize;
    while t0.elapsed() < Duration::from_secs(seconds) && i < tasks {
        i += 1;
        match core.submit_background("20", &format!("bench-{i}"), 60_000) {
            Ok(id) => ids.push(id),
            Err(_) => {
                rejected += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        if i.is_multiple_of(10) {
            peak_core = peak_core.max(rss_kib(std::process::id()).unwrap_or(0));
            peak_worker = peak_worker.max(rss_kib(worker_pid).unwrap_or(0));
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    let drain = Instant::now();
    while drain.elapsed() < Duration::from_secs(60)
        && !ids
            .iter()
            .all(|id| core.task_state(id).is_ok_and(|s| s == "DONE"))
    {
        peak_core = peak_core.max(rss_kib(std::process::id()).unwrap_or(0));
        peak_worker = peak_worker.max(rss_kib(worker_pid).unwrap_or(0));
        std::thread::sleep(Duration::from_millis(20));
    }
    stop.store(true, Ordering::SeqCst);
    let _ = pinger.join();

    // submit -> done latency from the durable event timestamps (millisecond resolution, no polling bias).
    let mut lat = latency_of(&ids);
    let mut pings = ping_us.lock().unwrap().clone();
    put("load_tasks_completed", format!("{}", lat.len()));
    put("load_tasks_rejected", format!("{rejected}"));
    put("load_seconds", format!("{:.1}", t0.elapsed().as_secs_f64()));
    put(
        "submit_to_done_p50_ms",
        format!("{:.1}", pct(&mut lat, 0.5)),
    );
    put(
        "submit_to_done_p95_ms",
        format!("{:.1}", pct(&mut lat, 0.95)),
    );
    put(
        "submit_to_done_p99_ms",
        format!("{:.1}", pct(&mut lat, 0.99)),
    );
    put("ping_samples", format!("{}", pings.len()));
    put("ping_p50_ms", format!("{:.3}", pct(&mut pings, 0.5)));
    put("ping_p95_ms", format!("{:.3}", pct(&mut pings, 0.95)));
    put("ping_p99_ms", format!("{:.3}", pct(&mut pings, 0.99)));
    put(
        "core_rss_mib",
        format!(
            "{:.1}",
            mib(peak_core.max(rss_kib(std::process::id()).unwrap_or(0)))
        ),
    );
    put("worker_rss_mib", format!("{:.1}", mib(peak_worker)));

    // Optional stress phase (`--stress`): all cores busy and some memory held, on the real machine, to see
    // what the person at the keyboard would feel. The memory is capped at a quarter of the machine so
    // the test cannot itself push it into swap.
    if std::env::args().any(|a| a == "--stress") {
        let total_mib = total_memory_bytes().unwrap_or(0) / (1 << 20);
        let mem_mib = arg("--stress-mem-mib")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1024)
            .min(total_mib / 4);
        let secs = arg("--stress-seconds")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(10);
        let threads = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
        let swap0 = SystemProbe.read().swap_used_mib;
        // The IPC pinger from the load phase has stopped; this one runs through the stress.
        let (stress_stop, stress_ping) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(std::sync::Mutex::new(Vec::<f64>::new())),
        );
        let stress_pinger = {
            let (stop, out, ipc) = (stress_stop.clone(), stress_ping.clone(), dir.join("ipc"));
            std::thread::spawn(move || {
                let mut c = jarvis_ipc::Client::connect(&ipc, "owner").expect("client");
                let mut n = 0u64;
                while !stop.load(Ordering::SeqCst) {
                    n += 1;
                    let t = Instant::now();
                    if c.call(&jarvis_ipc::request(
                        &format!("s{n}"),
                        "owner",
                        "ping",
                        "",
                        5_000,
                    ))
                    .is_ok()
                    {
                        out.lock().unwrap().push(t.elapsed().as_secs_f64() * 1000.0);
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            })
        };
        let burn = Arc::new(AtomicBool::new(false));
        let burners: Vec<_> = (0..threads)
            .map(|_| {
                let b = burn.clone();
                std::thread::spawn(move || {
                    let mut x = 1u64;
                    while !b.load(Ordering::Relaxed) {
                        for _ in 0..10_000 {
                            x = x
                                .wrapping_mul(6364136223846793005)
                                .wrapping_add(1442695040888963407);
                        }
                        std::hint::black_box(x);
                    }
                })
            })
            .collect();
        let mut hog = vec![0u8; (mem_mib as usize) << 20];
        for i in (0..hog.len()).step_by(4096) {
            hog[i] = 1;
        }
        let (mut level_max, mut load_tasks) = (jarvis_host::Level::Normal, Vec::new());
        let t_stress = Instant::now();
        let mut k = 0u32;
        while t_stress.elapsed() < Duration::from_secs(secs) {
            level_max = level_max.max(core.health().level);
            if k.is_multiple_of(5) {
                if let Ok(id) = core.submit("20", &format!("stress-{k}"), 60_000) {
                    load_tasks.push(id);
                }
            }
            k += 1;
            std::thread::sleep(Duration::from_millis(100));
        }
        let swap_peak = SystemProbe.read().swap_used_mib;
        burn.store(true, Ordering::Relaxed);
        for b in burners {
            let _ = b.join();
        }
        std::hint::black_box(&hog);
        drop(hog);
        wait_done(&load_tasks);
        stress_stop.store(true, Ordering::SeqCst);
        let _ = stress_pinger.join();
        let mut during: Vec<f64> = stress_ping.lock().unwrap().clone();
        let mut task_lat = latency_of(&load_tasks);
        put("stress_cpu_threads", format!("{threads}"));
        put("stress_mem_mib", format!("{mem_mib}"));
        put("stress_seconds", format!("{secs}"));
        put("stress_ping_samples", format!("{}", during.len()));
        put(
            "stress_ping_p95_ms",
            format!("{:.3}", pct(&mut during, 0.95)),
        );
        put(
            "stress_ping_max_ms",
            format!("{:.3}", pct(&mut during, 1.0)),
        );
        put(
            "stress_task_p95_ms",
            format!("{:.1}", pct(&mut task_lat, 0.95)),
        );
        put("stress_governor_level_max", level_max.as_str().to_string());
        put(
            "stress_swap_delta_mib",
            format!("{}", swap_peak.saturating_sub(swap0)),
        );
    }

    // "TTFT" for a mock provider: orchestration overhead only (no model is loaded in M1).
    let mut c = jarvis_companion::Companion::new(
        jarvis_companion::Identity::default(),
        Box::new(jarvis_companion::MockProvider::local("bench")),
    );
    let mut ttft: Vec<f64> = (0..500)
        .map(|k| {
            let t = Instant::now();
            let _ = c.say(&format!("hello {k}"));
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    put("ttft_mock_p50_ms", format!("{:.4}", pct(&mut ttft, 0.5)));
    put("ttft_mock_p95_ms", format!("{:.4}", pct(&mut ttft, 0.95)));
    put(
        "ttft_note",
        "mock provider: orchestration overhead only, no model loaded".into(),
    );

    let after = SystemProbe.read();
    put("pressure_before", format!("{:?}", before.pressure));
    put("pressure_after", format!("{:?}", after.pressure));
    put(
        "swap_used_mib",
        format!("{}", before.swap_used_mib.max(after.swap_used_mib)),
    );
    put("thermal_before", format!("{:?}", before.thermal));
    put("thermal_after", format!("{:?}", after.thermal));
    put(
        "battery_before_percent",
        before
            .battery_percent
            .map_or("n/a".into(), |p| p.to_string()),
    );
    put(
        "battery_after_percent",
        after
            .battery_percent
            .map_or("n/a".into(), |p| p.to_string()),
    );
    put("on_battery", format!("{:?}", after.on_battery));
    put("worker_restarts", format!("{}", core.health().restarts));
    put(
        "governor_level_changes",
        format!("{}", core.health().level_changes),
    );
    let drain_pct = match (
        before.battery_percent,
        after.battery_percent,
        after.on_battery,
    ) {
        (Some(b), Some(a), Some(true)) if t0.elapsed().as_secs() >= 600 => format!(
            "{:.2}",
            f64::from(b.saturating_sub(a)) * 3600.0 / t0.elapsed().as_secs_f64()
        ),
        _ => "not-measurable-in-short-run".into(),
    };
    put("battery_drain_percent_per_hour", drain_pct);

    svc.stop("owner");
    core.shutdown();
    let _ = std::fs::remove_dir_all(&dir);
    if let Some(out) = arg("--out") {
        let text: String = lines.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        std::fs::write(out, text).expect("write report");
    }
}

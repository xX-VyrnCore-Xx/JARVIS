//! JARVIS core daemon: `jarvisd --data DIR --worker PATH --ipc DIR [--config FILE]`.
//! Runs until SIGTERM/SIGINT, then shuts down gracefully (exit 0). Not installed or loaded by this repo.

use jarvis_core::{policy::Gate, Core, CoreConfig};
use std::path::PathBuf;

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1).cloned())
}

fn die(msg: &str) -> ! {
    eprintln!("jarvisd: {msg}");
    std::process::exit(1)
}

fn main() {
    let (Some(data), Some(worker), Some(ipc)) = (arg("--data"), arg("--worker"), arg("--ipc"))
    else {
        die("usage: jarvisd --data DIR --worker PATH --ipc DIR [--config FILE]");
    };
    let mut limits = None;
    let mut cfg = CoreConfig::new(&PathBuf::from(data), &PathBuf::from(worker));
    if let Some(p) = arg("--config") {
        let text = std::fs::read_to_string(&p).unwrap_or_else(|_| die("cannot read config"));
        let c = jarvis_config::load(&text).unwrap_or_else(|e| die(&e.to_string()));
        cfg = cfg.with_limits(&c);
        if c.security.proactive_enabled {
            let month = (c.budget.monthly_limit.max(0.0) * 1_000_000.0) as u64;
            limits = Some(jarvis_core::proactive::Limits {
                max_starts_per_day: 24,
                max_cost_micros_per_day: month / 30,
                monthly_limit_micros: month,
                share_percent: 50,
            });
        }
    }
    let core = Core::start(cfg, Gate::default()).unwrap_or_else(|e| die(&e.to_string()));
    let svc = core
        .serve_ipc(&PathBuf::from(ipc), "owner")
        .unwrap_or_else(|_| die("cannot bind ipc"));
    if let Some(l) = limits {
        // Scheduled work: due schedules are started (when the owner's switch is on) every few seconds.
        let runner = jarvis_core::proactive::Proactive::new(core.clone(), l);
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let _ = runner.tick(jarvis_contracts::now_unix_ms());
        });
    }
    println!("READY state={}", core.state().as_str());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|_| die("runtime"));
    rt.block_on(async {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .unwrap_or_else(|_| die("signal"));
        tokio::select! {
            _ = term.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
    });
    core.shutdown();
    svc.stop("owner");
}

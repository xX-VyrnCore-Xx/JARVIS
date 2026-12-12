//! A live check of the real NVIDIA NIM path with the app's own settings. Ignored by default: it needs the network
//! and a key, which is read only from the environment variable JARVIS_LIVE_NIM_KEY (never from a file) and kept
//! in memory. Run: JARVIS_LIVE_NIM_KEY=... cargo test -p jarvis-core --test live_nim -- --ignored --nocapture
//! It spends a few free-credit tokens. Nothing it prints contains the key.

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
use std::path::Path;
use std::sync::Arc;

#[test]
#[ignore = "needs the network and JARVIS_LIVE_NIM_KEY"]
fn the_real_nim_path_answers_with_the_apps_own_settings() {
    let key = std::env::var("JARVIS_LIVE_NIM_KEY").expect("JARVIS_LIVE_NIM_KEY");
    let dir = std::env::temp_dir().join(format!("jlive-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut c = CoreConfig::new(&dir, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    let cfg = jarvis_config::load(include_str!("../../../config/app/default.toml")).unwrap();
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", key.as_bytes()).unwrap();
    let net = Arc::new(jarvis_gateway::https::HttpsTransport::new(&[
        jarvis_core::ai::HOST,
    ]));
    core.attach_cloud_ai(
        &cfg.ai,
        include_str!("../../../config/app/providers.toml"),
        net,
        keys,
    )
    .unwrap();
    println!("status: {}", core.ai_status().unwrap());
    let t = std::time::Instant::now();
    let test = core.ai_test();
    println!("connection test ({} s): {test:?}", t.elapsed().as_secs());
    let project = core.create_project("Live").unwrap();
    for q in [
        "Ciao, chi sei?",
        "Spiegami in tre punti come funziona la fotosintesi clorofilliana.",
        "Scrivi una funzione Python che ordina una lista di numeri senza usare sorted().",
    ] {
        let t = std::time::Instant::now();
        let r = core.converse(&project, None, q, false);
        println!(
            "Q: {q}\n  {} s -> {:?}",
            t.elapsed().as_secs(),
            r.map(|v| v["reply"].to_string().chars().take(160).collect::<String>())
        );
    }
    println!("analytics today: {}", core.ai_analytics().unwrap()["today"]);
    core.shutdown();
}

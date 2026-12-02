//! Shared test harness: nine providers (eight cloud APIs plus a local mock), fixture transport,
//! manual clock, recording sleeper and log.

#![allow(dead_code)]

use jarvis_gateway::breaker::BreakerCfg;
use jarvis_gateway::gateway::{
    Clock, Gateway, LogSink, RetryCfg, Sleeper, StoreSink, TransferSink,
};
use jarvis_gateway::registry::{build_registry, load_config};
use jarvis_gateway::router::{BudgetView, StaticBudget, Weights};
use jarvis_gateway::transport::FixtureTransport;
use jarvis_privacy::egress::{Egress, TransferRecord};
use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
use jarvis_privacy::Classifier;
use jarvis_store::Store;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const CANARY: &str = "canary-7f3a9c1e5b2d";

pub struct ManualClock(pub AtomicU64);

impl Clock for ManualClock {
    fn now_ms(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

pub struct ManualSleeper {
    pub clock: Arc<ManualClock>,
    pub slept: Mutex<Vec<u64>>,
}

impl Sleeper for ManualSleeper {
    fn sleep_ms(&self, ms: u64) {
        self.slept.lock().unwrap().push(ms);
        self.clock.0.fetch_add(ms, Ordering::SeqCst);
    }
}

#[derive(Default)]
pub struct MemLog(pub Mutex<Vec<String>>);

impl LogSink for MemLog {
    fn log(&self, level: &str, msg: &str) {
        self.0.lock().unwrap().push(format!("{level} {msg}"));
    }
}

#[derive(Default)]
pub struct MemTransfers(pub Mutex<Vec<TransferRecord>>);

impl TransferSink for MemTransfers {
    fn record(&self, r: &TransferRecord) -> Result<(), jarvis_contracts::JarvisError> {
        self.0.lock().unwrap().push(r.clone());
        Ok(())
    }
}

/// (id, api, host, eval, latency, price in micros per Mtok (in, out), confidential mode)
pub type CloudRow = (
    &'static str,
    &'static str,
    &'static str,
    f64,
    u64,
    Option<(u64, u64)>,
    &'static str,
);

pub const CLOUD: [CloudRow; 8] = [
    (
        "anthropic",
        "anthropic",
        "anthropic.test",
        0.9,
        400,
        Some((3_000_000, 15_000_000)),
        "deny",
    ),
    (
        "openai",
        "openai",
        "openai.test",
        0.8,
        300,
        Some((2_500_000, 10_000_000)),
        "redact",
    ),
    (
        "google",
        "gemini",
        "google.test",
        0.7,
        250,
        Some((1_000_000, 4_000_000)),
        "deny",
    ),
    (
        "nim",
        "openai",
        "nim.test",
        0.6,
        200,
        Some((500_000, 1_000_000)),
        "deny",
    ),
    (
        "mistral",
        "openai",
        "mistral.test",
        0.55,
        220,
        Some((1_000_000, 3_000_000)),
        "deny",
    ),
    (
        "groq",
        "openai",
        "groq.test",
        0.5,
        60,
        Some((100_000, 300_000)),
        "deny",
    ),
    (
        "openrouter",
        "openai",
        "openrouter.test",
        0.65,
        350,
        None,
        "deny",
    ),
    (
        "compat",
        "openai",
        "compat.test",
        0.4,
        100,
        Some((200_000, 400_000)),
        "deny",
    ),
];

pub fn config_text(only: Option<&[&str]>, with_local: bool) -> String {
    let mut s = String::new();
    if with_local {
        s += "[[provider]]\nid = \"local-a\"\nkind = \"local\"\nenabled = true\nmodalities = [\"text\"]\ntools = false\ncontext_tokens = 8192\neval_score = 0.5\nlatency_ms = 50\n\n";
    }
    for (id, api, host, eval, lat, price, conf) in CLOUD {
        if only.is_some_and(|o| !o.contains(&id)) {
            continue;
        }
        // Every cloud provider can use tools except `compat`, and only anthropic/openai/google do images.
        let tools = id != "compat";
        let mods = if matches!(id, "anthropic" | "openai" | "google") {
            "[\"text\", \"image\"]"
        } else {
            "[\"text\"]"
        };
        s += &format!("[[provider]]\nid = \"{id}\"\nkind = \"cloud\"\napi = \"{api}\"\nbase_url = \"https://{host}\"\nmodel = \"m-{id}\"\nenabled = true\nmodalities = {mods}\ntools = {tools}\ncontext_tokens = 100000\neval_score = {eval}\nlatency_ms = {lat}\nconfidential = \"{conf}\"\n");
        if let Some((i, o)) = price {
            s += &format!("[provider.price]\ninput_micros_per_mtok = {i}\noutput_micros_per_mtok = {o}\ncurrency = \"EUR\"\nas_of_unix_ms = 1\n");
        }
        s += "\n";
    }
    s
}

pub fn key_of(id: &str) -> String {
    format!("test-key-{id}-SYNTHETIC")
}

pub struct Harness {
    pub gw: Gateway,
    pub transport: Arc<FixtureTransport>,
    pub clock: Arc<ManualClock>,
    pub sleeper: Arc<ManualSleeper>,
    pub log: Arc<MemLog>,
    pub transfers: Arc<MemTransfers>,
    pub budget: Arc<StaticBudget>,
    pub keys: Arc<MemoryKeyStore>,
}

pub fn harness(cfg_text: &str, cloud_enabled: bool) -> Harness {
    let transport = Arc::new(FixtureTransport::default());
    let keys = Arc::new(MemoryKeyStore::default());
    for (id, ..) in CLOUD {
        keys.put(&format!("provider:{id}"), key_of(id).as_bytes())
            .unwrap();
    }
    let cfg = load_config(cfg_text).expect("test config must be valid");
    let registry = build_registry(
        &cfg,
        transport.clone(),
        keys.clone(),
        BreakerCfg {
            threshold: 3,
            cooldown_ms: 30_000,
        },
    );
    let clock = Arc::new(ManualClock(AtomicU64::new(1_000_000)));
    let sleeper = Arc::new(ManualSleeper {
        clock: clock.clone(),
        slept: Mutex::new(vec![]),
    });
    let log = Arc::new(MemLog::default());
    let transfers = Arc::new(MemTransfers::default());
    let budget = Arc::new(StaticBudget {
        exhausted: Mutex::default(),
        capped: Default::default(),
    });
    let mut clf = Classifier::default();
    clf.register_canary(CANARY);
    let gw = Gateway {
        registry,
        egress: Egress::new(clf),
        budget: budget.clone() as Arc<dyn BudgetView>,
        transfers: transfers.clone(),
        log: Some(log.clone()),
        clock: clock.clone(),
        sleeper: sleeper.clone(),
        // Quality only: tests that need a predictable first choice get one; scoring has its own test.
        weights: Weights {
            quality: 1.0,
            cost: 0.0,
            latency: 0.0,
        },
        retry: RetryCfg::default(),
        cloud_enabled,
    };
    Harness {
        gw,
        transport,
        clock,
        sleeper,
        log,
        transfers,
        budget,
        keys,
    }
}

pub fn store_sink(tag: &str) -> (Arc<Store>, StoreSink) {
    let d = std::env::temp_dir().join(format!("jgw-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let s = Arc::new(Store::open(&d.join("jarvis.db")).unwrap());
    (s.clone(), StoreSink(s))
}

impl Harness {
    pub fn keys_remove(&self, id: &str) {
        self.keys.delete(&format!("provider:{id}")).unwrap();
    }
}

/// Same wiring as [`harness`] but with a caller-supplied transport and budget (for blocking transports
/// and the SQL ledger).
pub fn gateway_with(
    cfg_text: &str,
    transport: Arc<dyn jarvis_gateway::transport::Transport>,
    budget: Arc<dyn BudgetView>,
    clock: Arc<ManualClock>,
) -> Gateway {
    let keys = Arc::new(MemoryKeyStore::default());
    for (id, ..) in CLOUD {
        keys.put(&format!("provider:{id}"), key_of(id).as_bytes())
            .unwrap();
    }
    let cfg = load_config(cfg_text).expect("test config must be valid");
    let registry = build_registry(
        &cfg,
        transport,
        keys,
        BreakerCfg {
            threshold: 3,
            cooldown_ms: 30_000,
        },
    );
    let sleeper = Arc::new(ManualSleeper {
        clock: clock.clone(),
        slept: Mutex::new(vec![]),
    });
    let mut clf = Classifier::default();
    clf.register_canary(CANARY);
    Gateway {
        registry,
        egress: Egress::new(clf),
        budget,
        transfers: Arc::new(MemTransfers::default()),
        log: None,
        clock,
        sleeper,
        weights: Weights {
            quality: 1.0,
            cost: 0.0,
            latency: 0.0,
        },
        retry: RetryCfg::default(),
        cloud_enabled: true,
    }
}

pub fn temp_store(tag: &str) -> (Arc<Store>, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("jbud-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("jarvis.db");
    (Arc::new(Store::open(&p).unwrap()), p)
}

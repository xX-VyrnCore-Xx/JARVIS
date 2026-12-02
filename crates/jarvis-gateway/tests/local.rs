//! Local model lifecycle (REQ-AI-GATEWAY-004): on-demand load, quantization choice, idle unload,
//! memory pressure, versioned embeddings. A fake runtime stands in for MLX / llama.cpp; no model or
//! weight file exists anywhere in this test.

mod support;

use jarvis_gateway::adapter::{Adapter, Cancel, Capability, MockLocalAdapter};
use jarvis_gateway::breaker::BreakerCfg;
use jarvis_gateway::gateway::{Gateway, Options, RetryCfg, SystemClock, ThreadSleeper};
use jarvis_gateway::local::*;
use jarvis_gateway::registry::{ConfidentialMode, Entry, Kind, ProviderInfo, Registry};
use jarvis_gateway::router::{StaticBudget, Weights};
use jarvis_gateway::types::{GenRequest, Modality};
use jarvis_host::{FakeProbe, Pressure, Signals};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use support::{ManualClock, MemTransfers};

fn specs() -> Vec<ModelSpec> {
    let q = |n: &str, m: u64, q: f64| Quant {
        name: n.into(),
        mem_mib: m,
        quality: q,
    };
    let quants = vec![
        q("q8", 4500, 0.99),
        q("q5", 3200, 0.96),
        q("q4", 2600, 0.93),
        q("q2", 1500, 0.78),
    ];
    vec![
        ModelSpec {
            id: "m1".into(),
            dim: 8,
            quants: quants.clone(),
        },
        ModelSpec {
            id: "m2".into(),
            dim: 12,
            quants,
        },
    ]
}

struct Rig {
    mgr: Arc<ModelManager>,
    rt: Arc<FakeRuntime>,
    probe: Arc<FakeProbe>,
    clock: Arc<ManualClock>,
}

fn rig_with(policy: LocalPolicy) -> Rig {
    let rt = Arc::new(FakeRuntime::default());
    let probe = Arc::new(FakeProbe::new(Signals::default()));
    let clock = Arc::new(ManualClock(AtomicU64::new(1_000_000)));
    let mgr = ModelManager::new(rt.clone(), probe.clone(), clock.clone(), policy, specs());
    Rig {
        mgr,
        rt,
        probe,
        clock,
    }
}

fn policy() -> LocalPolicy {
    LocalPolicy {
        idle_ttl_ms: 60_000,
        max_loaded: 1,
        memory_budget_mib: 6_144,
        min_available_percent: 15,
        swap_limit_mib: 1_024,
        min_quality: 0.90,
        total_mem_mib: 16_384,
    }
}

fn rig() -> Rig {
    rig_with(policy())
}

fn loads(r: &Rig) -> u32 {
    r.rt.loads.load(Ordering::SeqCst)
}

#[test]
fn quantization_is_the_best_quality_that_fits_and_never_below_the_floor() {
    let s = &specs()[0];
    let pick = |free, floor| choose_quant(s, free, floor).map(|q| q.name.clone());
    assert_eq!(pick(8_000, 0.9).unwrap(), "q8");
    assert_eq!(pick(3_300, 0.9).unwrap(), "q5");
    assert_eq!(pick(2_700, 0.9).unwrap(), "q4");
    // Only q2 would fit but it is below the quality floor: refuse instead of degrading silently.
    assert_eq!(pick(1_600, 0.9), Err(LoadError::NoQuantization));
    assert_eq!(pick(1_600, 0.7).unwrap(), "q2");
    assert_eq!(pick(100, 0.0), Err(LoadError::NoQuantization));
    // Equal quality: the smaller one wins.
    let tie = ModelSpec {
        id: "t".into(),
        dim: 4,
        quants: vec![
            Quant {
                name: "big".into(),
                mem_mib: 900,
                quality: 0.95,
            },
            Quant {
                name: "small".into(),
                mem_mib: 400,
                quality: 0.95,
            },
        ],
    };
    assert_eq!(choose_quant(&tie, 1_000, 0.9).unwrap().name, "small");
}

#[test]
fn a_model_loads_on_first_use_only_and_is_reused() {
    let r = rig();
    assert_eq!(loads(&r), 0, "nothing is loaded before a request");
    drop(r.mgr.acquire("m1").unwrap());
    drop(r.mgr.acquire("m1").unwrap());
    drop(r.mgr.acquire("m1").unwrap());
    assert_eq!(loads(&r), 1);
    assert_eq!(r.rt.live(), vec![("m1".into(), "q8".into())]);
    assert_eq!(r.mgr.acquire("nope").err(), Some(LoadError::UnknownModel));
}

#[test]
fn test_ai_gateway_004_memory_pressure_prevents_a_second_model_load() {
    let r = rig();
    drop(r.mgr.acquire("m1").unwrap());
    for (what, f) in [
        (
            "warning",
            Box::new(|s: &mut Signals| s.pressure = Pressure::Warn) as Box<dyn Fn(&mut Signals)>,
        ),
        (
            "critical",
            Box::new(|s: &mut Signals| s.pressure = Pressure::Critical),
        ),
        ("swap", Box::new(|s: &mut Signals| s.swap_used_mib = 4_096)),
        (
            "low available memory",
            Box::new(|s: &mut Signals| s.mem_available_percent = Some(5)),
        ),
    ] {
        r.probe.set(Signals::default());
        r.probe.update(|s| f(s));
        let t = std::time::Instant::now();
        let e = r
            .mgr
            .acquire("m2")
            .err()
            .unwrap_or_else(|| panic!("{what}: load must be refused"));
        assert!(matches!(e, LoadError::Pressure(_)), "{what}: {e:?}");
        assert!(
            t.elapsed().as_millis() < 50,
            "{what}: refusal must be immediate"
        );
        assert_eq!(
            loads(&r),
            1,
            "{what}: the runtime must not be asked to load"
        );
    }
    // The model already resident keeps serving while the system is under pressure.
    r.probe.update(|s| s.pressure = Pressure::Critical);
    assert!(r.mgr.acquire("m1").is_ok());
    // And a first load is refused under pressure as well.
    let fresh = rig();
    fresh.probe.update(|s| s.pressure = Pressure::Warn);
    assert!(matches!(
        fresh.mgr.acquire("m1").err(),
        Some(LoadError::Pressure(_))
    ));
    assert_eq!(loads(&fresh), 0);
    // Pressure gone: the load succeeds.
    r.probe.set(Signals::default());
    assert!(r.mgr.acquire("m2").is_ok());
    assert_eq!(loads(&r), 2);
}

#[test]
fn a_second_model_never_evicts_one_that_is_in_use_but_replaces_an_idle_one() {
    let r = rig();
    let busy = r.mgr.acquire("m1").unwrap();
    let e = r.mgr.acquire("m2").err().unwrap();
    assert!(matches!(e, LoadError::NoRoom(_)), "{e:?}");
    assert_eq!(r.rt.unloads.load(Ordering::SeqCst), 0);
    assert_eq!(r.rt.live().len(), 1);
    drop(busy);
    drop(r.mgr.acquire("m2").unwrap());
    assert_eq!(r.rt.live(), vec![("m2".into(), "q8".into())]);
    assert_eq!(r.rt.unloads.load(Ordering::SeqCst), 1);
}

#[test]
fn idle_models_are_unloaded_and_models_in_use_are_not() {
    let r = rig();
    let lease = r.mgr.acquire("m1").unwrap();
    r.clock.0.fetch_add(600_000, Ordering::SeqCst);
    assert!(r.mgr.sweep().is_empty(), "a model in use is never unloaded");
    drop(lease);
    r.clock.0.fetch_add(59_000, Ordering::SeqCst);
    assert!(r.mgr.sweep().is_empty(), "not idle long enough");
    r.clock.0.fetch_add(2_000, Ordering::SeqCst);
    assert_eq!(r.mgr.sweep(), vec!["m1".to_string()]);
    assert!(r.rt.live().is_empty());
    // It comes back on demand.
    drop(r.mgr.acquire("m1").unwrap());
    assert_eq!(loads(&r), 2);
}

#[test]
fn pressure_unloads_idle_models_immediately() {
    let r = rig();
    let busy = r.mgr.acquire("m1").unwrap();
    r.probe.update(|s| s.pressure = Pressure::Warn);
    assert!(r.mgr.sweep().is_empty());
    drop(busy);
    assert_eq!(
        r.mgr.sweep(),
        vec!["m1".to_string()],
        "idle and under pressure: give the memory back"
    );
}

#[test]
fn the_quantization_follows_the_memory_that_is_available_now() {
    let r = rig();
    r.probe.update(|s| s.mem_available_percent = Some(20)); // 20 % of 16 GiB = 3276 MiB
    assert_eq!(r.mgr.acquire("m1").unwrap().quant.name, "q5");
    let r = rig();
    r.probe.update(|s| s.mem_available_percent = Some(17)); // 2785 MiB
    assert_eq!(r.mgr.acquire("m1").unwrap().quant.name, "q4");
    let mut small = policy();
    small.memory_budget_mib = 1_600; // budget too small for any acceptable quantization
    let r = rig_with(small);
    assert_eq!(r.mgr.acquire("m1").err(), Some(LoadError::NoQuantization));
    assert_eq!(loads(&r), 0);
}

#[test]
fn a_failing_runtime_leaves_nothing_registered_and_can_be_retried() {
    let r = rig();
    *r.rt.fail_load.lock().unwrap() = true;
    assert!(matches!(
        r.mgr.acquire("m1").err(),
        Some(LoadError::Runtime(_))
    ));
    assert!(r.mgr.loaded_models().is_empty());
    *r.rt.fail_load.lock().unwrap() = false;
    assert!(r.mgr.acquire("m1").is_ok());
}

#[test]
fn concurrent_requests_never_hold_two_models_when_one_is_allowed() {
    let r = rig();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let max_seen = Arc::new(AtomicU64::new(0));
    let monitor = {
        let (rt, stop, max_seen) = (r.rt.clone(), stop.clone(), max_seen.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                max_seen.fetch_max(rt.live().len() as u64, Ordering::SeqCst);
            }
        })
    };
    let handles: Vec<_> = (0..8)
        .map(|t| {
            let mgr = r.mgr.clone();
            std::thread::spawn(move || {
                for i in 0..200 {
                    let m = if (t + i) % 2 == 0 { "m1" } else { "m2" };
                    if let Ok(l) = mgr.acquire(m) {
                        std::thread::yield_now();
                        drop(l);
                    }
                }
            })
        })
        .collect();
    handles.into_iter().for_each(|h| h.join().unwrap());
    stop.store(true, Ordering::SeqCst);
    monitor.join().unwrap();
    assert!(
        max_seen.load(Ordering::SeqCst) <= 1,
        "saw {} resident models",
        max_seen.load(Ordering::SeqCst)
    );
}

fn cap() -> Capability {
    Capability {
        modalities: BTreeSet::from([Modality::Text]),
        tools: false,
        context_tokens: 8_192,
    }
}

fn info(id: &str, score: f64) -> ProviderInfo {
    ProviderInfo {
        id: id.into(),
        kind: Kind::Local,
        enabled: true,
        cap: cap(),
        price: None,
        eval_score: score,
        latency_ms: 50,
        confidential: ConfidentialMode::Deny,
    }
}

fn gateway(entries: Vec<Entry>) -> Gateway {
    Gateway {
        registry: Registry::new(
            entries,
            BreakerCfg {
                threshold: 3,
                cooldown_ms: 30_000,
            },
        ),
        egress: jarvis_privacy::egress::Egress::new(jarvis_privacy::Classifier::default()),
        budget: Arc::new(StaticBudget {
            exhausted: Mutex::default(),
            capped: Default::default(),
        }),
        transfers: Arc::new(MemTransfers::default()),
        log: None,
        clock: Arc::new(SystemClock),
        sleeper: Arc::new(ThreadSleeper),
        weights: Weights {
            quality: 1.0,
            cost: 0.0,
            latency: 0.0,
        },
        retry: RetryCfg::default(),
        cloud_enabled: false,
    }
}

#[test]
fn the_gateway_serves_from_the_local_model_and_fails_over_when_memory_is_short() {
    let r = rig();
    let local = Arc::new(LocalAdapter::new("local-big", "m1", r.mgr.clone(), cap()));
    let fallback = Arc::new(MockLocalAdapter::new("local-mock", cap()));
    let gw = gateway(vec![
        Entry {
            info: info("local-big", 0.9),
            adapter: local,
        },
        Entry {
            info: info("local-mock", 0.5),
            adapter: fallback.clone(),
        },
    ]);
    let ok = gw
        .generate(&GenRequest::text("hello"), &Options::default(), &mut |_| {})
        .unwrap();
    assert_eq!(ok.provider, "local-big");
    assert!(ok.text.starts_with("fake[m1@q8]"), "{}", ok.text);
    assert_eq!(loads(&r), 1);

    // A different, not yet loaded model under pressure: the request goes to the fallback instead.
    let r2 = rig();
    r2.probe.update(|s| s.pressure = Pressure::Critical);
    let big = Arc::new(LocalAdapter::new("local-big", "m1", r2.mgr.clone(), cap()));
    assert_eq!(big.health(), jarvis_gateway::adapter::HealthState::Degraded);
    let gw = gateway(vec![
        Entry {
            info: info("local-big", 0.9),
            adapter: big,
        },
        Entry {
            info: info("local-mock", 0.5),
            adapter: fallback.clone(),
        },
    ]);
    for _ in 0..5 {
        let out = gw
            .generate(&GenRequest::text("hello"), &Options::default(), &mut |_| {})
            .unwrap();
        assert_eq!(out.provider, "local-mock");
        assert!(out.failovers >= 1);
    }
    assert_eq!(loads(&r2), 0, "no model was loaded under pressure");
    // Memory pressure is not a provider fault: the breaker stays closed and the model returns when it clears.
    r2.probe.set(Signals::default());
    let back = gw
        .generate(&GenRequest::text("again"), &Options::default(), &mut |_| {})
        .unwrap();
    assert_eq!(back.provider, "local-big");
}

#[test]
fn a_model_stays_loaded_until_its_stream_has_been_consumed() {
    let r = rig();
    let a = LocalAdapter::new("l", "m1", r.mgr.clone(), cap());
    let mut stream = a
        .generate(&GenRequest::text("one two three"), &Cancel::default())
        .unwrap();
    r.clock.0.fetch_add(10_000_000, Ordering::SeqCst);
    assert!(
        r.mgr.sweep().is_empty(),
        "streaming keeps the model resident"
    );
    assert!(stream.next().is_some());
    drop(stream);
    r.clock.0.fetch_add(61_000, Ordering::SeqCst);
    assert_eq!(r.mgr.sweep(), vec!["m1".to_string()]);
}

#[test]
fn embeddings_are_reproducible_and_carry_a_version_stamp() {
    let r = rig();
    let e = Embedder::new(r.mgr.clone(), "m1");
    let (a, b) = (
        e.embed("the quick brown fox").unwrap(),
        e.embed("the quick brown fox").unwrap(),
    );
    assert_eq!(a, b, "same text, same model: identical vector");
    assert_eq!(a.vector.len(), 8);
    assert_eq!(a.version, "fake/m1/q8/d8/v1");
    assert!((a.cosine(&b).unwrap() - 1.0).abs() < 1e-5);
    let c = e.embed("something else entirely").unwrap();
    assert!(a.cosine(&c).unwrap() < 0.999);

    // Another quantization of the same model produces other numbers: its vectors must not be mixed in.
    let mut low = policy();
    low.memory_budget_mib = 3_300;
    let r2 = rig_with(low);
    let q5 = Embedder::new(r2.mgr.clone(), "m1")
        .embed("the quick brown fox")
        .unwrap();
    assert_eq!(q5.version, "fake/m1/q5/d8/v1");
    assert_ne!(q5.vector, a.vector);
    let err = a.cosine(&q5).unwrap_err();
    assert_eq!(
        (err.left.as_str(), err.right.as_str()),
        ("fake/m1/q8/d8/v1", "fake/m1/q5/d8/v1")
    );
    // Another model has another dimension and another stamp.
    assert_eq!(
        Embedder::new(r.mgr.clone(), "m2")
            .embed("x")
            .unwrap()
            .version,
        "fake/m2/q8/d12/v1"
    );
}

#[test]
fn the_shipped_model_table_loads_and_bad_tables_are_refused() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/local_models.toml"
    ))
    .unwrap();
    let c = load_config(&text).unwrap();
    assert_eq!(c.policy.max_loaded, 1);
    assert!(
        c.benchmark_source.contains("synthetic"),
        "the table must say it is not measured"
    );
    assert!(c.models[0].quants.iter().any(|q| q.name == "q4"));
    for (from, to) in [
        ("max_loaded = 1", "max_loaded = 0"),
        ("min_quality = 0.90", "min_quality = 1.5"),
        ("quality = 0.93", "quality = -0.1"),
        ("mem_mib = 2600", "mem_mib = 0"),
        (
            "source = \"synthetic placeholder, not measured\"",
            "source = \"\"",
        ),
        ("min_available_percent = 15", "min_available_percent = 101"),
    ] {
        assert!(text.contains(from), "{from}");
        assert!(
            load_config(&text.replace(from, to)).is_err(),
            "{to} must be refused"
        );
    }
    assert!(load_config(&text.replace("id = \"local-chat-small\"", "id = \"\"")).is_err());
}

//! Provider configuration: the shipped file is safe by default and bad files are rejected.

use jarvis_gateway::breaker::BreakerCfg;
use jarvis_gateway::registry::{build_registry, load_config, Kind};
use jarvis_gateway::router::{decide, RouteInput, StaticBudget, Weights};
use jarvis_gateway::transport::DisabledTransport;
use jarvis_gateway::types::GenRequest;
use jarvis_privacy::keystore::MemoryKeyStore;
use jarvis_privacy::Classifier;
use std::sync::Arc;

fn shipped() -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/providers.toml"),
    )
    .unwrap()
}

#[test]
fn the_shipped_config_enables_no_cloud_provider_and_configures_none() {
    let cfg = load_config(&shipped()).unwrap();
    assert_eq!(
        cfg.provider.len(),
        9,
        "local mock plus the eight cloud adapters"
    );
    let reg = build_registry(
        &cfg,
        Arc::new(DisabledTransport),
        Arc::new(MemoryKeyStore::default()),
        BreakerCfg::default(),
    );
    for e in reg.entries() {
        match e.info.kind {
            Kind::Local => assert!(e.info.enabled && e.adapter.is_configured(), "{}", e.info.id),
            Kind::Cloud => {
                assert!(!e.info.enabled, "{} must ship disabled", e.info.id);
                assert!(
                    e.info.price.is_none(),
                    "{}: prices are never assumed",
                    e.info.id
                );
                assert!(
                    !e.adapter.is_configured(),
                    "{}: no model and no credential",
                    e.info.id
                );
            }
        }
    }
    let ids: Vec<_> = reg.entries().iter().map(|e| e.info.id.as_str()).collect();
    for want in [
        "nvidia-nim",
        "anthropic",
        "openai",
        "google",
        "mistral",
        "groq",
        "openrouter",
        "compatible",
    ] {
        assert!(ids.contains(&want), "{want}");
    }
    // With the shipped config and cloud off, only the local provider is eligible.
    let req = GenRequest::text("hello");
    let clf = Classifier::default();
    let budget = StaticBudget::default();
    let d = decide(
        &reg,
        &Weights::default(),
        &RouteInput {
            req: &req,
            classifier: &clf,
            budget: &budget,
            agent: "",
            task_id: "",
            override_provider: None,
            cloud_enabled: false,
            now: 0,
        },
    );
    assert_eq!(d.ranked(), ["local-mock"]);
}

#[test]
fn invalid_provider_configs_are_rejected() {
    let good = "[[provider]]\nid = \"a\"\nkind = \"local\"\nenabled = true\nmodalities = [\"text\"]\ntools = false\ncontext_tokens = 10\neval_score = 0.5\nlatency_ms = 1\n";
    assert!(load_config(good).is_ok());
    let cloud = "[[provider]]\nid = \"c\"\nkind = \"cloud\"\napi = \"openai\"\nbase_url = \"https://x.test\"\nenabled = true\nmodalities = [\"text\"]\ntools = false\ncontext_tokens = 10\neval_score = 0.5\nlatency_ms = 1\n";
    assert!(load_config(cloud).is_ok());
    let bad = [
        good.replace("id = \"a\"", "id = \"A b\""),
        format!("{good}\n{good}"),
        good.replace("eval_score = 0.5", "eval_score = 1.5"),
        good.replace("context_tokens = 10", "context_tokens = 0"),
        good.replace("[\"text\"]", "[\"smell\"]"),
        good.replace("[\"text\"]", "[]"),
        good.replace("kind = \"local\"", "kind = \"edge\""),
        format!("{good}surprise = 1\n"),
        cloud.replace("https://x.test", "http://x.test"),
        cloud.replace("api = \"openai\"", "api = \"carrier-pigeon\""),
        cloud.replace("api = \"openai\"\n", ""),
        format!("{cloud}confidential = \"maybe\"\n"),
        format!("{good}base_url = \"https://x.test\"\n"),
        format!("{cloud}[provider.price]\ninput_micros_per_mtok = 1\noutput_micros_per_mtok = 1\ncurrency = \"\"\nas_of_unix_ms = 1\n"),
        "not toml [".to_string(),
    ];
    for (i, b) in bad.iter().enumerate() {
        assert!(load_config(b).is_err(), "case {i} must be rejected:\n{b}");
    }
}

const FAMILY: &str = r#"
[[provider]]
id = "nvidia-nim"
kind = "cloud"
api = "openai"
base_url = "https://integrate.api.nvidia.com/v1"
model = "m-general"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.5
latency_ms = 500

[[provider]]
id = "nvidia-nim-fast"
kind = "cloud"
api = "openai"
base_url = "https://integrate.api.nvidia.com/v1"
model = "m-fast"
key_from = "nvidia-nim"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.4
latency_ms = 200

[[provider]]
id = "alone"
kind = "cloud"
api = "openai"
base_url = "https://api.example.com/v1"
model = "m"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.4
latency_ms = 200
"#;

#[test]
fn a_model_entry_may_use_the_key_of_its_family_and_no_other_entry_may() {
    let cfg = load_config(FAMILY).unwrap();
    let keys = MemoryKeyStore::default();
    use jarvis_privacy::keystore::KeyStore as _;
    keys.put("provider:nvidia-nim", b"k").unwrap();
    let reg = build_registry(
        &cfg,
        Arc::new(DisabledTransport),
        Arc::new(keys),
        BreakerCfg::default(),
    );
    let configured = |id: &str| {
        reg.entries()
            .iter()
            .find(|e| e.info.id == id)
            .unwrap()
            .adapter
            .is_configured()
    };
    assert!(configured("nvidia-nim"));
    assert!(configured("nvidia-nim-fast"), "shares the family key");
    assert!(
        !configured("alone"),
        "a separate entry has no key of its own"
    );
}

#[test]
fn key_from_must_name_another_declared_provider_of_the_same_host() {
    let dangling = FAMILY.replace("key_from = \"nvidia-nim\"", "key_from = \"ghost\"");
    assert!(load_config(&dangling).is_err(), "unknown family");
    let other_host = FAMILY.replace("key_from = \"nvidia-nim\"", "key_from = \"alone\"");
    assert!(
        load_config(&other_host).is_err(),
        "a key is never sent to another host"
    );
    let to_self = FAMILY.replace(
        "key_from = \"nvidia-nim\"",
        "key_from = \"nvidia-nim-fast\"",
    );
    assert!(load_config(&to_self).is_err(), "not itself");
}

//! The NVIDIA NIM answer path (owner decision D2, ADR-019, ADR-024): fails closed until it is
//! configured, then answers a conversation turn through the gateway with the system prompt, the current
//! message and the earlier turns of that conversation, counted against the quota (a very high default, or the owner's own). The network is a recorded fixture; no host is contacted.

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_gateway::transport::{FixtureTransport, Step};
use jarvis_ipc::Client;
use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const REPLY: &str = include_str!("../../jarvis-gateway/tests/fixtures/openai.json");
const PROVIDERS: &str = r#"
[[provider]]
id = "nvidia-nim"
kind = "cloud"
api = "openai"
base_url = "https://integrate.api.nvidia.com/v1"
model = "test/model"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.5
latency_ms = 100
"#;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jai-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

fn ai(cloud: bool, free: bool) -> jarvis_config::Ai {
    jarvis_config::Ai {
        cloud_enabled: cloud,
        free_credits_only: free,
        max_local_generation_models: 1,
    }
}

fn call(cl: &mut Client, method: &str, payload: &Value) -> (String, String) {
    let key = jarvis_contracts::new_uuid();
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, &key, 10_000);
    r.payload = payload.to_string().into_bytes();
    let resp = cl.call(&r).unwrap();
    (
        resp.status,
        String::from_utf8_lossy(&resp.payload).into_owned(),
    )
}

#[test]
fn the_cloud_answer_path_fails_closed_then_answers_with_conversation_context_inside_its_quota() {
    let dir = tmp("ai");
    let core = start(&dir.join("d"));
    let p = core.create_project("Talk").unwrap();
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    );
    let keys = Arc::new(MemoryKeyStore::default());
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(svc.dir(), "owner").unwrap();

    // Off by default: the status says why, and the default answer is the honest no-model one.
    let (st, body) = call(&mut cl, "get.ai", &json!(""));
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (st.as_str(), v["configured"].clone(), v["ready"].clone()),
        ("OK", json!(false), json!(false))
    );
    assert!(v["blockers"][0]
        .as_str()
        .unwrap()
        .contains("cloud AI is off"));
    assert!(core.converse(&p, None, "hello", false).unwrap()["reply"]
        .as_str()
        .unwrap()
        .contains("No language model"));

    // Configuration must ask for it, and the provider must be enabled with a model on the official host.
    for (c, f) in [(false, false), (false, true)] {
        assert!(core
            .attach_cloud_ai(&ai(c, f), PROVIDERS, net.clone(), keys.clone())
            .is_err());
    }
    for bad in [
        PROVIDERS.replace("enabled = true", "enabled = false"),
        PROVIDERS.replace("model = \"test/model\"\n", ""),
        PROVIDERS.replace("integrate.api.nvidia.com", "evil.example"),
        PROVIDERS.replace("nvidia-nim", "other"),
    ] {
        assert!(
            core.attach_cloud_ai(&ai(true, false), &bad, net.clone(), keys.clone())
                .is_err(),
            "{bad}"
        );
    }
    assert_eq!(net.total_calls(), 0);

    // Attached with no key it is not ready and sends nothing; no quota has to be set (ADR-024).
    core.attach_cloud_ai(&ai(true, false), PROVIDERS, net.clone(), keys.clone())
        .unwrap();
    let v: Value = serde_json::from_str(&call(&mut cl, "get.ai", &json!("")).1).unwrap();
    assert_eq!(
        (
            v["configured"].clone(),
            v["ready"].clone(),
            v["key_present"].clone()
        ),
        (json!(true), json!(false), json!(false))
    );
    assert_eq!(
        v["blockers"].as_array().unwrap().len(),
        1,
        "only the key is missing: {v}"
    );
    assert!(
        !v.to_string().contains("test-key"),
        "the status never carries a key"
    );
    assert!(core.converse(&p, None, "first question", false).is_err());
    assert_eq!(net.total_calls(), 0);

    // The owner stores a key and a quota of two requests; bad quotas are refused.
    keys.put("provider:nvidia-nim", b"test-key").unwrap();
    assert_ne!(
        call(
            &mut cl,
            "set.ai.quota",
            &json!({"window": "year", "max_requests": 2, "max_tokens": 5000})
        )
        .0,
        "OK"
    );
    assert_ne!(
        call(
            &mut cl,
            "set.ai.quota",
            &json!({"window": "day", "max_requests": "x", "max_tokens": 1000})
        )
        .0,
        "OK"
    );
    let (st, body) = call(
        &mut cl,
        "set.ai.quota",
        &json!({"window": "day", "max_requests": 2, "max_tokens": 5000}),
    );
    assert_eq!(st, "OK", "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (v["ready"].clone(), v["model"].clone()),
        (json!(true), json!("test/model"))
    );

    // Two turns of one conversation: the second carries the first as history (owner decision, ADR-024), and nothing else.
    let r1 = core.converse(&p, None, "first question", false).unwrap();
    assert_eq!(r1["reply"], "Hello from the synthetic fixture.");
    let conv = r1["conversation"].as_str().unwrap().to_string();
    // The model writes Markdown (headings, lists, code blocks); the app draws it safely, so it is stored as such.
    let view = core.project_view(&p).unwrap();
    let msgs = view["conversations"][0]["messages"].as_array().unwrap();
    assert_eq!(
        (msgs[0]["role"].clone(), msgs[0]["format"].clone()),
        (json!("user"), json!("text"))
    );
    assert_eq!(
        (msgs[1]["role"].clone(), msgs[1]["format"].clone()),
        (json!("assistant"), json!("markdown"))
    );
    core.converse(&p, Some(&conv), "second question", false)
        .unwrap();
    let sent = net.requests("integrate.api.nvidia.com");
    assert_eq!(sent.len(), 2);
    assert!(sent[0].url.starts_with("https://integrate.api.nvidia.com/"));
    let (b0, b1) = (&sent[0].body, &sent[1].body);
    assert!(b0.contains("first question") && b0.contains("test/model"));
    assert!(
        b1.contains("second question")
            && b1.contains("first question")
            && b1.contains("Hello from")
            && b1.contains("You are JARVIS")
            && b1.contains("language-tagged code blocks")
            && b1.contains("Never claim to read or change files")
            && !b1.contains("test-key"),
        "the second turn carries the conversation and no key: {b1}"
    );

    // The quota counts them (real usage from the provider: 19 tokens each) and the third is refused.
    let v: Value = serde_json::from_str(&call(&mut cl, "get.ai", &json!("")).1).unwrap();
    assert_eq!(
        (
            v["credits"][0]["requests"].clone(),
            v["credits"][0]["tokens"].clone()
        ),
        (json!(2), json!(38))
    );
    assert!(core
        .converse(&p, Some(&conv), "third question", false)
        .is_err());
    assert_eq!(net.total_calls(), 2, "an exhausted quota sends nothing");
    // The owner's words are kept even when no answer came.
    assert!(core
        .add_message(&p, Some(&conv), "user", "text", "kept")
        .is_ok());
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn source_like_messages_are_refused_or_withheld_before_the_nim_transport() {
    let dir = tmp("sourceprivacy");
    let core = start(&dir.join("d"));
    let project = core.create_project("Talk").unwrap();
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    );
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", b"test-key").unwrap();
    core.attach_cloud_ai(&ai(true, false), PROVIDERS, net.clone(), keys)
        .unwrap();

    let code = "fn main() { println!(\"private source\"); }";
    let first = core
        .add_message(&project, None, "user", "text", code)
        .unwrap();
    let conversation = first["conversation"].as_str().unwrap();
    core.converse(&project, Some(conversation), "What did I share?", false)
        .unwrap();
    let sent = net.requests("integrate.api.nvidia.com");
    assert_eq!(sent.len(), 1);
    assert!(sent[0]
        .body
        .contains("[withheld: source-like content kept local]"));
    assert!(!sent[0].body.contains("private source"));

    let blocked = core
        .converse(
            &project,
            Some(conversation),
            "Review this:\n```rust\nfn main() {}\n```",
            false,
        )
        .unwrap_err();
    assert!(blocked.message.contains("stays local"));
    assert_eq!(net.total_calls(), 1, "source-like input never reaches NIM");
    core.shutdown();
}

#[test]
fn the_settings_the_app_writes_on_first_start_load_and_attach_the_answer_path() {
    let cfg = jarvis_config::load(include_str!("../../../config/app/default.toml")).unwrap();
    assert!(cfg.ai.cloud_enabled && cfg.budget.monthly_limit == 0.0);
    let dir = tmp("defaults");
    let core = start(&dir.join("d"));
    let net = Arc::new(FixtureTransport::default());
    let keys = Arc::new(MemoryKeyStore::default());
    core.attach_cloud_ai(
        &cfg.ai,
        include_str!("../../../config/app/providers.toml"),
        net.clone(),
        keys,
    )
    .unwrap();
    // Without a key it is not ready, and only the key is missing: no quota or other step.
    let v = core.ai_status().unwrap();
    assert_eq!(v["ready"], json!(false));
    assert_eq!(v["blockers"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(net.total_calls(), 0);
    // Every tier has more than one model to fall back on, and the models the live test showed unusable are gone.
    let models = v["models"].as_array().unwrap();
    let ids: Vec<&str> = models.iter().filter_map(|m| m["model"].as_str()).collect();
    for m in [
        "nvidia/nemotron-3.5-bolt-e4b",
        "poolside/laguna-xs-2.1",
        "nvidia/nemotron-3.5-super-vl-120b-a12b",
        "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
        "nvidia/nemotron-3-ultra-550b-a55b",
    ] {
        assert!(ids.contains(&m), "{m} missing from {ids:?}");
    }
    for gone in ["google/gemma-3-12b-it", "mistralai/mistral-large-4-1t-a52b"] {
        assert!(!ids.contains(&gone), "{gone} must not be a default");
    }
    let tier = |name: &str| models.iter().filter(|m| m["tier"] == json!(name)).count();
    assert!(tier("fast") >= 2 && tier("general") >= 2 && tier("strong") >= 1);
    core.shutdown();
}

#[test]
fn the_connection_test_says_why_it_failed_and_never_carries_a_key_or_a_reply_body() {
    let dir = tmp("aitest");
    let core = start(&dir.join("d"));
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", b"nvapi-secret-value")
        .unwrap();
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(svc.dir(), "owner").unwrap();
    let fail = |status: u16, body: &str| {
        let net = Arc::new(FixtureTransport::default());
        net.always(
            "integrate.api.nvidia.com",
            Step::Respond {
                status,
                body: body.into(),
            },
        );
        core.attach_cloud_ai(&ai(true, false), PROVIDERS, net, keys.clone())
            .unwrap();
        core.ai_test().unwrap_err().message
    };
    // Each failure names its own cause, so the owner knows what to fix.
    assert!(fail(401, "{\"detail\":\"nvapi-secret-value\"}").contains("rejected the key"));
    assert!(fail(404, "{}").contains("model name"));
    assert!(fail(429, "{}").contains("rate limiting"));
    assert!(fail(500, "{}").contains("server problem"));
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Fail(jarvis_gateway::transport::TransportError::Connect),
    );
    core.attach_cloud_ai(&ai(true, false), PROVIDERS, net, keys.clone())
        .unwrap();
    assert!(core
        .ai_test()
        .unwrap_err()
        .message
        .contains("internet connection"));
    // A working path answers the test through the IPC method the window uses.
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    );
    core.attach_cloud_ai(&ai(true, false), PROVIDERS, net, keys.clone())
        .unwrap();
    let (st, body) = call(&mut cl, "ai.test", &json!(""));
    assert_eq!(st, "OK");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["ok"], json!(true));
    assert_eq!(v["model"], json!("test/model"));
    assert!(!body.contains("nvapi-secret-value"));
}

#[test]
fn the_status_remembers_the_last_answer_and_the_last_failure_without_secrets() {
    let dir = tmp("lastlink");
    let core = start(&dir.join("d"));
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", b"nvapi-secret-value")
        .unwrap();
    // Nothing has been asked yet: no history is claimed.
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 401,
            body: "{\"detail\":\"nvapi-secret-value\"}".into(),
        },
    );
    core.attach_cloud_ai(&ai(true, false), PROVIDERS, net, keys.clone())
        .unwrap();
    let s = core.ai_status().unwrap();
    assert_eq!(s["link"]["last_ok_at"], Value::Null);
    assert_eq!(s["link"]["last_error"], Value::Null);
    assert_eq!(s["link"]["ok"], json!(0));
    // A failure is kept with its reason (key echoed by the provider is not part of it).
    core.ai_test().unwrap_err();
    let s = core.ai_status().unwrap();
    assert_eq!(s["link"]["failed"], json!(1));
    let reason = s["link"]["last_error"]["reason"].as_str().unwrap();
    assert!(reason.contains("rejected the key"), "{reason}");
    assert!(!s.to_string().contains("nvapi-secret-value"));
    assert!(s["link"]["last_error"]["at"].as_i64().unwrap() > 0);
    // A fresh attachment starts a fresh history; a working answer is remembered with its time and speed.
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    );
    core.attach_cloud_ai(&ai(true, false), PROVIDERS, net, keys)
        .unwrap();
    core.ai_test().unwrap();
    let s = core.ai_status().unwrap();
    assert_eq!(s["link"]["ok"], json!(1));
    assert!(s["link"]["last_ok_at"].as_i64().unwrap() > 0);
    assert!(s["link"]["last_latency_ms"].is_u64());
    assert_eq!(s["link"]["failed"], json!(0));
    assert_eq!(s["link"]["last_error"], Value::Null);
    core.shutdown();
}

const FAMILY: &str = r#"
[[provider]]
id = "nvidia-nim"
kind = "cloud"
api = "openai"
base_url = "https://integrate.api.nvidia.com/v1"
model = "m/general"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.5
latency_ms = 100

[[provider]]
id = "nvidia-nim-fast"
kind = "cloud"
api = "openai"
base_url = "https://integrate.api.nvidia.com/v1"
model = "m/fast"
key_from = "nvidia-nim"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.4
latency_ms = 50

[[provider]]
id = "nvidia-nim-strong"
kind = "cloud"
api = "openai"
base_url = "https://integrate.api.nvidia.com/v1"
model = "m/strong"
key_from = "nvidia-nim"
enabled = true
modalities = ["text"]
tools = false
context_tokens = 8192
eval_score = 0.9
latency_ms = 900
"#;

fn models_used(net: &FixtureTransport) -> Vec<String> {
    net.requests("integrate.api.nvidia.com")
        .iter()
        .map(|r| {
            let b: Value = serde_json::from_str(&r.body).unwrap();
            b["model"].as_str().unwrap().to_string()
        })
        .collect()
}

#[test]
fn the_orchestrator_picks_the_model_by_the_kind_of_request_and_falls_back_when_one_fails() {
    let dir = tmp("orch");
    let core = start(&dir.join("d"));
    let p = core.create_project("Orch").unwrap();
    let net = Arc::new(FixtureTransport::default());
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    );
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", b"test-key").unwrap();
    core.attach_cloud_ai(&ai(true, false), FAMILY, net.clone(), keys)
        .unwrap();

    // A greeting is quick work, a plain question is general work, a long analysis is hard work.
    core.converse(&p, None, "ciao jarvis", false).unwrap();
    core.converse(
        &p,
        None,
        "what is the capital of Australia and why was it chosen",
        false,
    )
    .unwrap();
    core.converse(
        &p,
        None,
        "Analizza i pro e i contro di cambiare piano tariffario e ragiona passo passo",
        false,
    )
    .unwrap();
    assert_eq!(models_used(&net), ["m/fast", "m/general", "m/strong"]);

    // The status lists every model with its role and still says ready with the one shared key.
    let v = core.ai_status().unwrap();
    assert_eq!(v["ready"], json!(true), "{v}");
    let roles: Vec<(String, String)> = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["tier"].as_str().unwrap().into(),
                m["model"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        roles,
        [
            ("general".to_string(), "m/general".to_string()),
            ("fast".into(), "m/fast".into()),
            ("strong".into(), "m/strong".into())
        ]
    );
    assert!(!v.to_string().contains("test-key"));
    core.shutdown();
}

#[test]
fn when_the_chosen_model_is_gone_the_next_one_answers_and_a_total_failure_is_reported() {
    let dir = tmp("orch-fail");
    let core = start(&dir.join("d"));
    let p = core.create_project("Orch").unwrap();
    let net = Arc::new(FixtureTransport::default());
    // The first call (the fast model) is refused as gone; every later call works.
    net.push(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 410,
            body: "{}".into(),
        },
    );
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    );
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", b"test-key").unwrap();
    core.attach_cloud_ai(&ai(true, false), FAMILY, net.clone(), keys)
        .unwrap();
    core.converse(&p, None, "ciao", false).unwrap();
    assert_eq!(
        models_used(&net),
        ["m/fast", "m/general"],
        "fast was tried first, then the general model answered"
    );

    let net2 = Arc::new(FixtureTransport::default());
    net2.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 410,
            body: "{}".into(),
        },
    );
    let core2 = start(&dir.join("d2"));
    let p2 = core2.create_project("Orch").unwrap();
    let keys2 = Arc::new(MemoryKeyStore::default());
    keys2.put("provider:nvidia-nim", b"test-key").unwrap();
    core2
        .attach_cloud_ai(&ai(true, false), FAMILY, net2.clone(), keys2)
        .unwrap();
    let e = core2.converse(&p2, None, "ciao", false).unwrap_err();
    assert!(
        e.message.contains("410") || e.message.contains("no longer offered"),
        "{}",
        e.message
    );
    assert_eq!(models_used(&net2).len(), 3, "each model was tried once");
    core.shutdown();
    core2.shutdown();
}

#[test]
fn the_connection_test_checks_every_model_and_reports_each_failure_but_fails_only_when_none_answers(
) {
    let dir = tmp("orch-test");
    let core = start(&dir.join("d"));
    let net = Arc::new(FixtureTransport::default());
    net.push(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    ); // general
    net.push(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 410,
            body: "{}".into(),
        },
    ); // fast
    net.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 200,
            body: REPLY.into(),
        },
    );
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("provider:nvidia-nim", b"test-key").unwrap();
    core.attach_cloud_ai(&ai(true, false), FAMILY, net.clone(), keys)
        .unwrap();
    // Two of three work: the test succeeds and names the one that does not, with its reason.
    let v = core.ai_test().unwrap();
    assert_eq!(v["ok"], json!(true));
    let failed = v["failed"].as_array().unwrap();
    assert_eq!(failed.len(), 1, "{v}");
    assert_eq!(failed[0]["model"], json!("m/fast"));
    assert!(
        failed[0]["reason"].as_str().unwrap().contains("410")
            || failed[0]["reason"]
                .as_str()
                .unwrap()
                .contains("no longer offered")
    );
    assert!(!v.to_string().contains("test-key"));
    core.shutdown();

    // Nothing answers: now it is an error that lists every model.
    let dir2 = tmp("orch-test-none");
    let core2 = start(&dir2.join("d"));
    let net2 = Arc::new(FixtureTransport::default());
    net2.always(
        "integrate.api.nvidia.com",
        Step::Respond {
            status: 403,
            body: "{}".into(),
        },
    );
    let keys2 = Arc::new(MemoryKeyStore::default());
    keys2.put("provider:nvidia-nim", b"test-key").unwrap();
    core2
        .attach_cloud_ai(&ai(true, false), FAMILY, net2, keys2)
        .unwrap();
    let e = core2.ai_test().unwrap_err();
    for m in ["m/general", "m/fast", "m/strong"] {
        assert!(e.message.contains(m), "{m}: {}", e.message);
    }
    core2.shutdown();
}

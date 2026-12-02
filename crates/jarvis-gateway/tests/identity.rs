//! Persistent identity and the self-model (REQ-COGNITIVE-003). No provider is contacted: calls are
//! answered by recorded synthetic fixtures.

mod support;

use jarvis_gateway::adapter::{Capability, MockLocalAdapter};
use jarvis_gateway::breaker::BreakerCfg;
use jarvis_gateway::gateway::Options;
use jarvis_gateway::identity::*;
use jarvis_gateway::registry::{ConfidentialMode, Entry, Kind, ProviderInfo, Registry};
use jarvis_gateway::selfmodel::{Inputs, SelfModel, State};
use jarvis_gateway::transport::Step;
use jarvis_gateway::types::{GenRequest, Modality};
use std::collections::BTreeSet;
use std::sync::Arc;
use support::*;

const OPENAI: &str = include_str!("fixtures/openai.json");
const ANTHROPIC: &str = include_str!("fixtures/anthropic.json");
const GEMINI: &str = include_str!("fixtures/gemini.json");

fn shipped() -> Identity {
    Identity::parse(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/identity.toml"
        ))
        .unwrap(),
    )
    .unwrap()
}

fn langs(id: &Identity) -> Vec<String> {
    id.languages.clone()
}

fn cap() -> Capability {
    Capability {
        modalities: BTreeSet::from([Modality::Text]),
        tools: false,
        context_tokens: 8_192,
    }
}

fn entry(id: &str, kind: Kind, enabled: bool) -> Entry {
    Entry {
        info: ProviderInfo {
            id: id.into(),
            kind,
            enabled,
            cap: cap(),
            price: None,
            eval_score: 0.5,
            latency_ms: 40,
            confidential: ConfidentialMode::Deny,
        },
        adapter: Arc::new(MockLocalAdapter::new(id, cap())),
    }
}

fn registry(cloud_on: bool) -> Registry {
    Registry::new(
        vec![
            entry("local-a", Kind::Local, true),
            entry("cloud-a", Kind::Cloud, cloud_on),
        ],
        BreakerCfg {
            threshold: 2,
            cooldown_ms: 30_000,
        },
    )
}

#[test]
fn the_shipped_profile_is_valid_and_bad_profiles_are_refused() {
    let id = shipped();
    assert_eq!(id.name, "JARVIS");
    for t in [
        "professional",
        "intelligent",
        "contextually ironic",
        "multilingual",
    ] {
        assert!(id.traits.iter().any(|x| x == t), "{t}");
    }
    assert_eq!(id.languages, ["en", "it", "es"]);
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/identity.toml"
    ))
    .unwrap();
    for (from, to) in [
        ("name = \"JARVIS\"", "name = \"\""),
        ("languages = [\"en\", \"it\", \"es\"]", "languages = [\"it\", \"en\", \"es\"]"),
        ("languages = [\"en\", \"it\", \"es\"]", "languages = [\"en\", \"it\", \"es\", \"fr\"]"),
        ("languages = [\"en\", \"it\", \"es\"]", "languages = [\"en\", \"it\"]"),
        ("languages = [\"en\", \"it\", \"es\"]", "languages = [\"en\", \"IT\", \"es\"]"),
        ("traits = [\"professional\", \"intelligent\", \"contextually ironic\", \"multilingual\"]", "traits = []"),
        ("\"divorzio\",", "\"\","),
    ] {
        assert!(text.contains(from), "{from}");
        assert!(Identity::parse(&text.replace(from, to)).is_err(), "{to} must be refused");
    }
    assert!(Identity::parse("name = 3").is_err());
}

#[test]
fn profiles_are_versioned_persistent_and_can_be_rolled_back() {
    let (store, path) = temp_store("identity-versions");
    let ids = IdentityStore(&store);
    assert!(ids.active().unwrap().is_none());
    let mut v1 = shipped();
    assert_eq!(ids.save(&v1, "initial").unwrap(), 1);
    v1.name = "JARVIS-2".into();
    assert_eq!(ids.save(&v1, "renamed").unwrap(), 2);
    assert_eq!(ids.active().unwrap().unwrap().1.name, "JARVIS-2");
    // An invalid profile is refused and changes nothing.
    let mut bad = v1.clone();
    bad.languages = vec!["it".into()];
    assert!(ids.save(&bad, "bad").is_err());
    assert_eq!(ids.versions().unwrap().len(), 2);
    ids.activate(1).unwrap();
    assert_eq!(ids.active().unwrap().unwrap(), (1, shipped()));
    assert!(ids.activate(9).is_err());
    assert_eq!(
        ids.active().unwrap().unwrap().0,
        1,
        "an unknown version changes nothing"
    );
    // Survives a restart.
    drop(store);
    let reopened = jarvis_store::Store::open(&path).unwrap();
    assert_eq!(IdentityStore(&reopened).active().unwrap().unwrap().0, 1);
    // A damaged row is reported, not trusted.
    reopened
        .write(|tx| {
            tx.execute(
                "UPDATE identity_profiles SET body='{\"name\":\"x\"}' WHERE version=1",
                [],
            )
        })
        .unwrap();
    assert!(IdentityStore(&reopened).active().is_err());
}

#[test]
fn language_is_detected_per_message_with_english_as_the_fallback() {
    let id = shipped();
    let l = langs(&id);
    for (text, want) in [
        ("What is the status of my project and how are you?", "en"),
        (
            "Come stai? Puoi dirmi che cosa c'è nel mio calendario per domani?",
            "it",
        ),
        (
            "¿Puedes decirme qué hay en mi calendario para mañana? Es para el lunes",
            "es",
        ),
        (
            "Pourrais-tu me dire où est le fichier pour mon projet avec les notes",
            "en",
        ), // French is not a supported language
        ("", "en"),
        ("12345 ???", "en"),
        ("Der Termin ist nicht für mich, ich kannst", "en"), // German is not supported either
    ] {
        assert_eq!(detect_language(text, &l), want, "{text}");
    }
    assert_eq!(
        detect_language("Come stai? Non è per me", &["en".into()]),
        "en",
        "only supported languages are returned"
    );
}

#[test]
fn irony_is_withheld_on_sensitive_topics_in_every_language() {
    let id = shipped();
    for t in [
        "My father died last week and I need to write the funeral speech",
        "Abbiamo avuto un data breach e un licenziamento",
        "Mi madre tiene una enfermedad grave, necesito ayuda",
        "the doctor gave me a DIAGNOSIS yesterday",
    ] {
        assert!(!irony_allowed(&id, t), "{t}");
    }
    for t in [
        "Reschedule my dentist, I forgot again",
        "Che tempo fa domani?",
        "¿Qué hora es en Tokio?",
    ] {
        assert!(irony_allowed(&id, t), "{t}");
    }
    let model = SelfModel::capture(
        &registry(true),
        0,
        &Inputs {
            cloud_enabled: true,
            ..Inputs::default()
        },
    );
    assert!(system_prompt(&id, &model, "my uncle died").contains("Humor: none"));
    assert!(system_prompt(&id, &model, "any plan for lunch?").contains("irony is welcome"));
}

#[test]
fn the_persona_follows_the_language_of_the_user() {
    let id = shipped();
    let model = SelfModel::default();
    let it = system_prompt(&id, &model, "Come stai? Puoi aiutarmi con il calendario?");
    assert!(
        it.contains(&id.persona["it"]) && !it.contains(&id.persona["en"]) && it.contains("(it)")
    );
    let es = system_prompt(&id, &model, "¿Puedes decirme qué hay para el lunes?");
    assert!(es.contains(&id.persona["es"]) && es.contains("(es)"));
    let en = system_prompt(&id, &model, "What is on my calendar?");
    assert!(en.contains(&id.persona["en"]));
    for p in [&it, &es, &en] {
        assert!(
            p.contains("You are JARVIS")
                && p.contains("professional, intelligent, contextually ironic, multilingual")
        );
    }
}

#[test]
fn test_cognitive_003_a_provider_switch_retains_the_persona() {
    let id = shipped();
    let model = SelfModel::capture(
        &registry(true),
        0,
        &Inputs {
            cloud_enabled: true,
            ..Inputs::default()
        },
    );
    let user = "What is on my calendar tomorrow?";
    let prompt = system_prompt(&id, &model, user);
    let req = with_persona(&GenRequest::text(user), &prompt);
    let h = harness(
        &config_text(Some(&["anthropic", "openai", "google"]), true),
        true,
    );
    let mut seen = vec![];
    for (id_, host, body) in [
        ("anthropic", "anthropic.test", ANTHROPIC),
        ("openai", "openai.test", OPENAI),
        ("google", "google.test", GEMINI),
    ] {
        h.transport.push(
            host,
            Step::Respond {
                status: 200,
                body: body.into(),
            },
        );
        let o = Options {
            override_provider: Some(id_.into()),
            ..Options::default()
        };
        let out =
            h.gw.generate(&req, &o, &mut |_| {})
                .unwrap_or_else(|e| panic!("{id_}: {e}"));
        assert_eq!(out.provider, id_);
        let sent = &h.transport.requests(host)[0];
        // Each wire format carries the persona in its own place; the text itself is identical.
        let body: serde_json::Value = serde_json::from_str(&sent.body).unwrap();
        let flat = body.to_string();
        assert!(flat.contains("You are JARVIS"), "{id_}: persona missing");
        assert!(
            flat.contains(&id.persona["en"].replace('"', "\\\"")),
            "{id_}: persona text missing"
        );
        assert!(
            flat.contains("Current capabilities"),
            "{id_}: self-model missing"
        );
        seen.push(id_);
    }
    assert_eq!(seen.len(), 3);
    // Failover keeps it too: the first provider is down, the second receives the same persona.
    let h = harness(&config_text(Some(&["anthropic", "openai"]), true), true);
    h.transport.always(
        "anthropic.test",
        Step::Respond {
            status: 503,
            body: String::new(),
        },
    );
    h.transport.push(
        "openai.test",
        Step::Respond {
            status: 200,
            body: OPENAI.into(),
        },
    );
    let out =
        h.gw.generate(&req, &Options::default(), &mut |_| {})
            .unwrap();
    assert_eq!(out.provider, "openai");
    assert!(h.transport.requests("openai.test")[0]
        .body
        .contains("You are JARVIS"));
}

#[test]
fn test_cognitive_003_the_self_model_reflects_what_is_disabled_or_down() {
    let on = SelfModel::capture(
        &registry(true),
        1_000,
        &Inputs {
            cloud_enabled: true,
            proactive_enabled: true,
            ..Inputs::default()
        },
    );
    assert_eq!(on.state_of("provider:cloud-a"), Some(State::Enabled));
    assert_eq!(on.state_of("cloud generation"), Some(State::Enabled));
    assert_eq!(on.state_of("proactivity"), Some(State::Enabled));

    // The owner turns cloud use off: the model changes, and so does the prompt.
    let off = SelfModel::capture(
        &registry(true),
        1_000,
        &Inputs {
            cloud_enabled: false,
            ..Inputs::default()
        },
    );
    assert_eq!(off.state_of("cloud generation"), Some(State::Disabled));
    assert_eq!(off.state_of("provider:cloud-a"), Some(State::Disabled));
    assert_eq!(off.state_of("proactivity"), Some(State::Disabled));
    assert_ne!(on.describe_for_prompt(), off.describe_for_prompt());
    assert!(off.describe_for_prompt().contains("cloud generation: OFF"));
    assert!(on
        .describe_for_prompt()
        .contains("cloud generation: available"));

    // One provider disabled in configuration.
    let one = SelfModel::capture(
        &registry(false),
        1_000,
        &Inputs {
            cloud_enabled: true,
            ..Inputs::default()
        },
    );
    assert_eq!(one.state_of("provider:cloud-a"), Some(State::Disabled));
    assert_eq!(one.state_of("local generation"), Some(State::Enabled));
    assert_eq!(one.state_of("cloud generation"), Some(State::Unavailable));

    // A provider that fails is "unavailable", not silently still "available".
    let reg = registry(true);
    for _ in 0..2 {
        reg.record_failure("local-a", jarvis_gateway::adapter::ErrKind::Server, 1_000);
    }
    let down = SelfModel::capture(
        &reg,
        1_001,
        &Inputs {
            cloud_enabled: true,
            ..Inputs::default()
        },
    );
    assert_eq!(down.state_of("provider:local-a"), Some(State::Unavailable));
    assert_eq!(down.state_of("local generation"), Some(State::Unavailable));
    assert!(down
        .describe_for_prompt()
        .contains("local generation: temporarily unavailable"));
    // After the cool-down it recovers in the model as well.
    let later = SelfModel::capture(
        &reg,
        100_000,
        &Inputs {
            cloud_enabled: true,
            ..Inputs::default()
        },
    );
    assert_eq!(later.state_of("provider:local-a"), Some(State::Enabled));
}

#[test]
fn only_capabilities_and_limits_reach_a_prompt_while_resources_goals_and_performance_stay_local() {
    let mut inputs = Inputs {
        cloud_enabled: true,
        goals: vec!["SECRET-GOAL-plan-the-merger".into()],
        ..Inputs::default()
    };
    inputs
        .resources
        .insert("ram_free".into(), "SECRET-RES-9021MB".into());
    let m = SelfModel::capture(&registry(true), 0, &inputs);
    assert_eq!(m.goals, ["SECRET-GOAL-plan-the-merger"]);
    assert_eq!(m.resources["ram_free"], "SECRET-RES-9021MB");
    assert!(m.performance.keys().any(|k| k == "latency_ms:cloud-a"));
    let prompt = system_prompt(&shipped(), &m, "hello there my friend");
    for leak in [
        "SECRET-GOAL",
        "SECRET-RES",
        "latency_ms",
        "cloud-a",
        "local-a",
        "provider:",
    ] {
        assert!(!prompt.contains(leak), "{leak} must not be in a prompt");
    }
}

#[test]
fn the_self_model_is_stored_and_read_back() {
    let (store, _) = temp_store("selfmodel");
    assert!(SelfModel::latest(&store).unwrap().is_none());
    let a = SelfModel::capture(
        &registry(true),
        0,
        &Inputs {
            cloud_enabled: true,
            goals: vec!["one".into()],
            ..Inputs::default()
        },
    );
    a.save(&store).unwrap();
    let b = SelfModel::capture(
        &registry(true),
        0,
        &Inputs {
            cloud_enabled: false,
            ..Inputs::default()
        },
    );
    b.save(&store).unwrap();
    assert_eq!(SelfModel::latest(&store).unwrap().unwrap(), b);
    assert_ne!(a, b);
}

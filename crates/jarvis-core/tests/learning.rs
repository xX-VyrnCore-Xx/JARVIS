//! The learning view (M10, fifth engine). Real core, real socket, real database, synthetic data only.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jln-{}-{tag}", std::process::id()));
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

fn call(cl: &mut Client, method: &str, payload: &Value) -> (String, Value) {
    // Reads ignore the key; the one effectful call below needs it, so a refusal is about the method.
    let key = if method.starts_with("get") {
        String::new()
    } else {
        jarvis_contracts::new_uuid()
    };
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, &key, 10_000);
    r.payload = payload.to_string().into_bytes();
    let resp = cl.call(&r).unwrap();
    // An error carries its text in `message` and no payload.
    let text = if resp.status == "OK" {
        String::from_utf8_lossy(&resp.payload).into_owned()
    } else {
        resp.message.clone()
    };
    (
        resp.status,
        serde_json::from_str(&text).unwrap_or(json!(text)),
    )
}

#[test]
fn learning_is_visible_without_its_cases_or_settings_and_nothing_is_collected() {
    let data = tmp("data");
    let core = start(&data);
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    // Empty at first, and it says nothing is collected and why.
    let (st, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["collecting"], false);
    assert!(v["reason"]
        .as_str()
        .unwrap()
        .contains("nothing is collected"));
    for k in ["consents", "datasets", "strategies", "evals"] {
        assert!(v[k].as_array().unwrap().is_empty(), "{k}");
    }

    // Data made by the learning engine itself (synthetic) shows up as names and counts only.
    let mut reg = jarvis_learning::Registry::new();
    reg.add("tone", 1, Box::new(|s: &str| s.to_string()));
    let l = jarvis_learning::Learning::new(core.store(), reg);
    l.consent("outcomes", true, 10).unwrap();
    l.consent("demonstration:mail", false, 11).unwrap();
    let cases = [
        jarvis_learning::Case {
            input: "SECRETWORD-in-1".into(),
            expected: "SECRETWORD-out-1".into(),
        },
        jarvis_learning::Case {
            input: "in-2".into(),
            expected: "out-2".into(),
        },
    ];
    let ds = l.add_dataset("replies", "outcomes", &cases, 12).unwrap();
    l.propose(
        "tone",
        1,
        jarvis_learning::Kind::Prompt,
        "PRIVATE-SETTING",
        "agent:x",
        13,
    )
    .unwrap();

    let (st, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(st, "OK");
    let consents = v["consents"].as_array().unwrap();
    assert_eq!(consents.len(), 2);
    assert!(consents
        .iter()
        .any(|c| c["scope"] == "outcomes" && c["granted"] == true));
    assert!(consents
        .iter()
        .any(|c| c["scope"] == "demonstration:mail" && c["granted"] == false));
    let d = &v["datasets"][0];
    assert_eq!(
        (
            d["name"].as_str(),
            d["version"].as_i64(),
            d["cases"].as_i64()
        ),
        (Some("replies"), Some(1), Some(2))
    );
    assert!(ds.sha256.starts_with(d["sha256"].as_str().unwrap()));
    let s = &v["strategies"][0];
    assert_eq!(
        (
            s["name"].as_str(),
            s["state"].as_str(),
            s["active"].as_bool()
        ),
        (Some("tone"), Some("candidate"), Some(false))
    );
    assert_eq!(s["approved_by"], serde_json::Value::Null);
    let body = v.to_string();
    assert!(
        !body.contains("SECRETWORD") && !body.contains("PRIVATE-SETTING"),
        "no cases, no settings"
    );

    drop(cl);
    drop(svc);
    core.shutdown();
}

#[test]
fn the_owner_can_allow_and_refuse_only_the_fixed_learning_scopes_and_nothing_is_collected() {
    let core = start(&tmp("consent-data"));
    let ipc = tmp("consent-ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let granted = |v: &Value, scope: &str| {
        v["scopes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["scope"] == scope)
            .map(|s| s["granted"] == true)
    };

    // Everything is refused until the owner chooses.
    let (_, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(v["scopes"].as_array().unwrap().len(), 2);
    assert!(v["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["granted"] == false && s["label"].is_string()));

    // Allow one scope, then take it back.
    let (st, v) = call(
        &mut cl,
        "learning.consent",
        &json!({"scope": "outcomes", "granted": true}),
    );
    assert_eq!(st, "OK");
    assert_eq!(granted(&v, "outcomes"), Some(true));
    assert_eq!(granted(&v, "demonstration:general"), Some(false));
    let (_, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(granted(&v, "outcomes"), Some(true));
    // The engine itself honours it: a dataset can now be stored under that scope, and not under the other.
    let l = jarvis_learning::Learning::new(core.store(), jarvis_learning::Registry::new());
    let case = [jarvis_learning::Case {
        input: "in".into(),
        expected: "out".into(),
    }];
    assert!(l.add_dataset("d", "outcomes", &case, 1).is_ok());
    assert!(l
        .add_dataset("d2", "demonstration:general", &case, 1)
        .is_err());
    let (_, v) = call(
        &mut cl,
        "learning.consent",
        &json!({"scope": "outcomes", "granted": false}),
    );
    assert_eq!(granted(&v, "outcomes"), Some(false));
    assert!(
        l.add_dataset("d3", "outcomes", &case, 2).is_err(),
        "withdrawn permission stops storing at once"
    );

    // Anything else is refused: unknown scope, scope of the engine's own form, a missing or non-boolean value.
    for p in [
        json!({"scope": "everything", "granted": true}),
        json!({"scope": "demonstration:bank", "granted": true}),
        json!({"scope": "outcomes"}),
        json!({"scope": "outcomes", "granted": "yes"}),
        json!({"granted": true}),
    ] {
        let (st, _) = call(&mut cl, "learning.consent", &p);
        assert_ne!(st, "OK", "{p}");
    }
    // A permission records a choice only: still nothing collected.
    let (_, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(v["collecting"], false);

    drop(cl);
    drop(svc);
    core.shutdown();
}

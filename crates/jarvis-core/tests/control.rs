//! The owner's control surface over the real socket (REQ-UX-900, core side): inspect and delete
//! memory, set autonomy ceilings, and stop everything. Real core, real database.

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use jarvis_memory::{Candidate, MemType, Memory, Sensitivity};
use jarvis_store::Store;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jctl-{}-{tag}", std::process::id()));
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

fn call(cl: &mut Client, method: &str, key: &str, payload: &Value) -> (String, String) {
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, key, 10_000);
    r.payload = payload
        .as_str()
        .map_or_else(|| payload.to_string(), str::to_string)
        .into_bytes();
    let resp = cl.call(&r).unwrap();
    (
        resp.status,
        String::from_utf8_lossy(&resp.payload).into_owned(),
    )
}

fn remember(s: &Store, body: &str) -> String {
    Memory::new(s, &["user"])
        .propose(
            &Candidate {
                kind: MemType::Semantic,
                scope: "owner".into(),
                actor: "owner".into(),
                body: body.into(),
                source: "user:chat".into(),
                confidence: 80,
                sensitivity: Sensitivity::Normal,
            },
            jarvis_contracts::now_unix_ms(),
        )
        .unwrap()
        .id
}

#[test]
fn test_ux_900_the_owner_can_inspect_memory_set_policy_and_stop_everything() {
    let dir = tmp("ux900");
    let data = dir.join("d");
    let core = start(&data);
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let side = Store::open(&data.join("jarvis.db")).unwrap();
    let keep = remember(&side, "the printer is on the second floor");
    let gone = remember(&side, "badger lives in the garden");

    // Inspect: the newest items, then a search.
    let (st, body) = call(&mut cl, "get.memory", "", &json!({"limit": 10}));
    assert_eq!(st, "OK", "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 2);
    assert!(v["items"][0]["sources"].is_array(), "provenance is shown");
    let (_, body) = call(
        &mut cl,
        "get.memory",
        "",
        &json!({"query": "printer floor"}),
    );
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
    assert_eq!(v["items"][0]["id"], keep);

    // Delete one: it is gone from the list and from search.
    assert_eq!(call(&mut cl, "memory.forget", "k1", &json!(gone)).0, "OK");
    let (_, body) = call(&mut cl, "get.memory", "", &json!({}));
    assert!(!body.contains("badger"));
    assert_ne!(
        call(&mut cl, "memory.forget", "k2", &json!("mem-nope")).0,
        "OK"
    );

    // Policy: nothing set means the strictest; the owner sets a ceiling and sees it back.
    let (_, body) = call(&mut cl, "get.policy", "", &json!(""));
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(
        (
            v["ceilings"].as_array().unwrap().len(),
            v["safe_mode"].as_bool()
        ),
        (0, Some(false))
    );
    let (st, body) = call(
        &mut cl,
        "set.policy",
        "k3",
        &json!({"layer": "global", "subject": "*", "level": "L3"}),
    );
    assert_eq!(st, "OK", "{body}");
    assert!(body.contains("\"L3\""));
    assert_ne!(
        call(
            &mut cl,
            "set.policy",
            "k4",
            &json!({"layer": "global", "subject": "*", "level": "L9"})
        )
        .0,
        "OK"
    );
    assert_ne!(
        call(
            &mut cl,
            "set.policy",
            "k5",
            &json!({"layer": "nowhere", "subject": "*", "level": "L1"})
        )
        .0,
        "OK"
    );

    // Stop everything: the queued task is cancelled, new work is refused, and it survives a restart.
    let (st, id) = call(&mut cl, "task.submit", "k6", &json!("hello"));
    assert_eq!(st, "OK", "{id}");
    let (st, stopped) = call(&mut cl, "emergency.trip", "k7", &json!("test"));
    assert_eq!(st, "OK", "{stopped}");
    assert!(stopped.starts_with("STOPPED"));
    let (st, _) = call(&mut cl, "task.submit", "k8", &json!("more"));
    assert_ne!(st, "OK", "no new work in safe mode");
    let (_, body) = call(&mut cl, "get.policy", "", &json!(""));
    assert!(body.contains("\"safe_mode\":true"));
    drop(cl);
    drop(svc);
    core.shutdown();
    let core = start(&data);
    let svc = core.serve_ipc(&dir.join("ipc2"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc2"), "owner").unwrap();
    assert_ne!(
        call(&mut cl, "task.submit", "k9", &json!("again")).0,
        "OK",
        "safe mode survives a restart"
    );
    assert_eq!(call(&mut cl, "emergency.resume", "k10", &json!("")).0, "OK");
    assert_eq!(call(&mut cl, "task.submit", "k11", &json!("now")).0, "OK");
    drop(cl);
    drop(svc);
    core.shutdown();
}

//! The knowledge engine behind the daemon (M10, "connect the engines", first engine). Real core,
//! real socket, real database, synthetic files only.

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jkn-{}-{tag}", std::process::id()));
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
    // `knowledge.sync` writes the index, so it carries an idempotency key; reads ignore it.
    let key = if method == "knowledge.sync" {
        jarvis_contracts::new_uuid()
    } else {
        String::new()
    };
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, &key, 10_000);
    r.payload = payload.to_string().into_bytes();
    let resp = cl.call(&r).unwrap();
    let text = String::from_utf8_lossy(&resp.payload).into_owned();
    (
        resp.status,
        serde_json::from_str(&text).unwrap_or(json!(text)),
    )
}

#[test]
fn knowledge_is_off_without_folders_and_reads_only_the_authorized_one_when_attached() {
    let data = tmp("data");
    let docs = tmp("docs");
    let other = tmp("other");
    std::fs::write(
        docs.join("plan.md"),
        "The quarterly review is led by Marta.\n\nBudget approval deadline is the 15th.",
    )
    .unwrap();
    std::fs::write(
        other.join("secret.md"),
        "Hidden quarterly review notes outside the folder.",
    )
    .unwrap();

    let core = start(&data);
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    // Off by default: says why, reads nothing, and a sync or search is refused.
    let (st, v) = call(&mut cl, "get.knowledge", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["enabled"], false);
    assert!(v["reason"].as_str().unwrap().contains("knowledge.roots"));
    assert_ne!(call(&mut cl, "knowledge.sync", &json!({})).0, "OK");
    assert_ne!(
        call(
            &mut cl,
            "get.knowledge.search",
            &json!({"query": "quarterly"})
        )
        .0,
        "OK"
    );

    // Attaching with a missing or relative folder is refused.
    assert!(core.attach_knowledge(&[]).is_err());
    assert!(core
        .attach_knowledge(&[PathBuf::from("relative/dir")])
        .is_err());
    assert!(core.attach_knowledge(&[docs.join("nope")]).is_err());

    // Attached: nothing is indexed until the owner syncs.
    core.attach_knowledge(std::slice::from_ref(&docs)).unwrap();
    let (_, v) = call(&mut cl, "get.knowledge", &json!({}));
    assert_eq!(v["enabled"], true);
    assert_eq!(v["chunks"], 0);
    let (st, v) = call(
        &mut cl,
        "get.knowledge.search",
        &json!({"query": "quarterly"}),
    );
    assert_eq!(st, "OK", "search before sync: {v}");
    assert_eq!(v["passages"].as_array().unwrap().len(), 0);

    let (st, v) = call(&mut cl, "knowledge.sync", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["added"], 1);
    let (_, v) = call(&mut cl, "get.knowledge", &json!({}));
    assert_eq!(v["chunks"], 2);

    // A hit carries its file, its chunk id and the untrusted mark; nothing from the other folder.
    let (st, v) = call(
        &mut cl,
        "get.knowledge.search",
        &json!({"query": "quarterly review led", "limit": 5}),
    );
    assert_eq!(st, "OK");
    let hits = v["passages"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0]["path"].as_str().unwrap().ends_with("plan.md"));
    assert_eq!(hits[0]["untrusted"], true);
    assert!(hits[0]["text"].as_str().unwrap().contains("Marta"));
    assert!(!v.to_string().contains("Hidden"));

    // A bad query or limit is refused and a second sync changes nothing.
    assert_ne!(
        call(&mut cl, "get.knowledge.search", &json!({"query": ""})).0,
        "OK"
    );
    assert_ne!(
        call(
            &mut cl,
            "get.knowledge.search",
            &json!({"query": "x1", "limit": 500})
        )
        .0,
        "OK"
    );
    let (_, v) = call(&mut cl, "knowledge.sync", &json!({}));
    assert_eq!(v["unchanged"], 1);
    assert_eq!(v["added"], 0);

    drop(cl);
    drop(svc);
    core.shutdown();
}

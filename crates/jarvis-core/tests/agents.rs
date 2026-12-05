//! The agent profile view (M10, fourth engine). Real core, real socket, real database.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jtl-{}-{tag}", std::process::id()));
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
    let text = String::from_utf8_lossy(&resp.payload).into_owned();
    (
        resp.status,
        serde_json::from_str(&text).unwrap_or(json!(text)),
    )
}

#[test]
fn the_fifteen_profiles_are_visible_with_honest_tool_status_and_creation_needs_approval() {
    let data = tmp("data");
    let core = start(&data);
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    let (st, v) = call(&mut cl, "get.agents", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["creation"], "approval");
    assert!(v["reason"].as_str().unwrap().contains("approve"));
    assert!(v["live"].as_array().unwrap().is_empty());
    let profiles = v["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 15);
    assert!(profiles.iter().all(|p| {
        p["name"].is_string()
            && !p["tools"].as_array().unwrap().is_empty()
            && p["tools"].as_array().unwrap().iter().all(|t| {
                ["implemented", "planned", "unavailable"].contains(&t["status"].as_str().unwrap())
            })
    }));
    // `fs.list` is the one tool that runs today; a tool that does not run is never shown as running.
    let generalist = profiles.iter().find(|p| p["name"] == "generalist").unwrap();
    let status = |id: &str| {
        generalist["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .map(|t| t["status"].as_str().unwrap().to_string())
    };
    assert_eq!(status("fs.list").as_deref(), Some("implemented"));
    assert_ne!(status("web.research").as_deref(), Some("implemented"));

    // There is no way to create an agent over the socket.
    let (st, _) = call(&mut cl, "agent.create", &json!({}));
    assert_ne!(st, "OK");

    drop(cl);
    drop(svc);
    core.shutdown();
}

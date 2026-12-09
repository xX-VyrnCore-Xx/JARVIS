//! The tool registry behind the daemon (M10, "connect the engines", second engine). Real core,
//! real socket, real database, synthetic folders only.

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
    // A tool run is effectful, so it carries an idempotency key; reads ignore it.
    let key = if method == "tool.run" {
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
fn tools_are_off_without_folders_and_the_read_only_tool_stays_inside_them_with_an_audit_trail() {
    let data = tmp("data");
    let docs = tmp("docs");
    let other = tmp("other");
    std::fs::write(docs.join("b-notes.txt"), "x").unwrap();
    std::fs::write(docs.join("a-plan.md"), "x").unwrap();
    std::fs::create_dir_all(docs.join("sub")).unwrap();
    std::fs::write(other.join("outside.txt"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&other, docs.join("escape")).unwrap();

    let core = start(&data);
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    // Off by default: says why, and nothing runs.
    let (st, v) = call(&mut cl, "get.tools", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["enabled"], false);
    assert!(v["reason"].as_str().unwrap().contains("tools.roots"));
    let (st, _) = call(
        &mut cl,
        "tool.run",
        &json!({"tool": "fs.list", "args": {"path": docs}}),
    );
    assert_ne!(st, "OK");

    // A bad folder list is refused.
    assert!(core.attach_tools(&[]).is_err());
    assert!(core.attach_tools(&[PathBuf::from("relative")]).is_err());
    assert!(core.attach_tools(&[docs.join("missing")]).is_err());

    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    let (_, v) = call(&mut cl, "get.tools", &json!({}));
    assert_eq!(v["enabled"], true);
    let tools = v["tools"].as_array().unwrap();
    assert_eq!(
        tools.len(),
        22,
        "the whole catalog is listed, with honest statuses"
    );
    let fs = tools.iter().find(|t| t["id"] == "fs.list").unwrap();
    assert_eq!(fs["status"], "implemented");
    assert_eq!(fs["risk"], "R0");
    assert_eq!(
        tools
            .iter()
            .filter(|t| t["status"] == "implemented")
            .count(),
        3
    );

    // The first real tool lists names, sorted, and says its result is untrusted data.
    let (st, v) = call(
        &mut cl,
        "tool.run",
        &json!({"tool": "fs.list", "args": {"path": docs}}),
    );
    assert_eq!(st, "OK", "{v}");
    assert_eq!(v["untrusted"], true);
    let names: Vec<&str> = v["data"]["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap())
        .collect();
    assert!(names.starts_with(&["a-plan.md", "b-notes.txt"]));
    assert!(v["trace_id"].as_str().is_some());
    // A sub-folder inside the root is allowed.
    assert_eq!(
        call(
            &mut cl,
            "tool.run",
            &json!({"tool": "fs.list", "args": {"path": docs.join("sub")}})
        )
        .0,
        "OK"
    );

    // Refused: a folder outside the root, a link that leaves it, a `..` escape, an unimplemented
    // tool, an unknown tool, an extra argument and a missing one.
    for (label, body) in [
        (
            "outside",
            json!({"tool": "fs.list", "args": {"path": other}}),
        ),
        (
            "symlink",
            json!({"tool": "fs.list", "args": {"path": docs.join("escape")}}),
        ),
        (
            "dotdot",
            json!({"tool": "fs.list", "args": {"path": format!("{}/sub/../../", docs.display())}}),
        ),
        ("unimplemented", json!({"tool": "shell.run", "args": {}})),
        ("unknown", json!({"tool": "no.such", "args": {}})),
        (
            "extra",
            json!({"tool": "fs.list", "args": {"path": docs, "recursive": true}}),
        ),
        ("missing", json!({"tool": "fs.list", "args": {}})),
    ] {
        assert_ne!(
            call(&mut cl, "tool.run", &body).0,
            "OK",
            "{label} must be refused"
        );
    }
    // The IPC contract still demands an idempotency key for a run.
    let mut r = jarvis_ipc::request(
        &jarvis_contracts::new_uuid(),
        "owner",
        "tool.run",
        "",
        10_000,
    );
    r.payload = json!({"tool": "fs.list", "args": {"path": docs}})
        .to_string()
        .into_bytes();
    assert_ne!(cl.call(&r).unwrap().status, "OK");

    // The audit trail records every attempt with its outcome, and never what a tool returned.
    let (st, v) = call(&mut cl, "get.tools.audit", &json!({"limit": 50}));
    assert_eq!(st, "OK");
    let rows = v["records"].as_array().unwrap();
    assert_eq!(rows.iter().filter(|r| r["outcome"] == "allowed").count(), 2);
    assert!(rows.iter().filter(|r| r["outcome"] == "refused").count() >= 7);
    assert!(rows
        .iter()
        .all(|r| r["actor"] == "owner" && r["tool"].is_string()));
    let body = v.to_string();
    assert!(
        !body.contains("a-plan.md") && !body.contains("b-notes.txt"),
        "results are not stored"
    );

    drop(cl);
    drop(svc);
    core.shutdown();
}

//! The workflow engine behind the daemon (M10, "connect the engines", third engine): durable runs
//! whose steps are read-only tool calls. Real core, socket and database; synthetic folders only.

use jarvis_core::policy::Gate;
use jarvis_core::recovery::{Incident, Notice, Notifier};
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jwf-{}-{tag}", std::process::id()));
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
    let effectful = matches!(
        method,
        "workflow.start" | "emergency.trip" | "emergency.resume"
    );
    let key = if effectful {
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

fn run_view(cl: &mut Client, id: &str) -> Value {
    let (_, v) = call(cl, "get.workflows", &json!({}));
    v["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

fn wait_for(cl: &mut Client, id: &str, states: &[&str]) -> Value {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let v = run_view(cl, id);
        if states.iter().any(|s| v["state"] == *s) {
            return v;
        }
        assert!(
            Instant::now() < end,
            "run {id} did not reach {states:?}: {v}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn step<'a>(run: &'a Value, name: &str) -> &'a Value {
    run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == name)
        .unwrap()
}

#[test]
fn workflows_need_tools_run_read_only_steps_in_order_stop_on_a_refusal_and_cancel_on_emergency() {
    let data = tmp("data");
    let docs = tmp("docs");
    let other = tmp("other");
    std::fs::write(docs.join("a.txt"), "x").unwrap();
    std::fs::create_dir_all(docs.join("sub")).unwrap();
    std::fs::write(docs.join("sub").join("deep.txt"), "x").unwrap();
    std::fs::write(other.join("outside.txt"), "x").unwrap();

    let core = start(&data);
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    let ok_flow = json!({"steps": [
        {"name": "top", "tool": "fs.list", "args": {"path": docs}},
        {"name": "inner", "tool": "fs.list", "args": {"path": docs.join("sub")}, "deps": ["top"]},
    ]});

    // Off: tools are not attached, so a workflow is refused and nothing is stored.
    assert_ne!(call(&mut cl, "workflow.start", &ok_flow).0, "OK");
    let (st, v) = call(&mut cl, "get.workflows", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["enabled"], false);
    assert_eq!(v["runs"].as_array().unwrap().len(), 0);

    core.attach_tools(std::slice::from_ref(&docs)).unwrap();

    // Bad definitions are refused before anything is stored: a cycle, an unknown dependency, a step
    // that repeats a name, a tool that cannot run, a missing tool, too many steps, a bad attempt count.
    let many: Vec<Value> = (0..21)
        .map(|i| json!({"name": format!("s{i}"), "tool": "fs.list", "args": {"path": docs}}))
        .collect();
    for (label, body) in [
        (
            "cycle",
            json!({"steps": [{"name": "a", "tool": "fs.list", "args": {"path": docs}, "deps": ["b"]}, {"name": "b", "tool": "fs.list", "args": {"path": docs}, "deps": ["a"]}]}),
        ),
        (
            "unknown dep",
            json!({"steps": [{"name": "a", "tool": "fs.list", "args": {"path": docs}, "deps": ["zzz"]}]}),
        ),
        (
            "duplicate",
            json!({"steps": [{"name": "a", "tool": "fs.list", "args": {"path": docs}}, {"name": "a", "tool": "fs.list", "args": {"path": docs}}]}),
        ),
        (
            "not implemented",
            json!({"steps": [{"name": "a", "tool": "shell.run", "args": {}}]}),
        ),
        ("no tool", json!({"steps": [{"name": "a", "args": {}}]})),
        ("no steps", json!({"steps": []})),
        ("too many", json!({"steps": many})),
        (
            "attempts",
            json!({"steps": [{"name": "a", "tool": "fs.list", "args": {"path": docs}, "max_attempts": 9}]}),
        ),
    ] {
        assert_ne!(
            call(&mut cl, "workflow.start", &body).0,
            "OK",
            "{label} must be refused"
        );
    }
    assert_eq!(
        call(&mut cl, "get.workflows", &json!({})).1["runs"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // A good run: both steps succeed in order; the first result is the listing of the folder.
    let (st, v) = call(&mut cl, "workflow.start", &ok_flow);
    assert_eq!(st, "OK", "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    let run = wait_for(&mut cl, &id, &["SUCCEEDED", "FAILED"]);
    assert_eq!(run["state"], "SUCCEEDED", "{run}");
    assert_eq!(step(&run, "top")["state"], "SUCCEEDED");
    assert!(step(&run, "top")["result"]
        .as_str()
        .unwrap()
        .contains("a.txt"));
    assert!(step(&run, "inner")["result"]
        .as_str()
        .unwrap()
        .contains("deep.txt"));
    assert_eq!(step(&run, "top")["tool"], "fs.list");

    // A step outside the folders is refused by the tool policy: the run fails, the step after it is
    // skipped (it never runs), and the earlier step keeps its result.
    let bad = json!({"steps": [
        {"name": "ok", "tool": "fs.list", "args": {"path": docs}},
        {"name": "escape", "tool": "fs.list", "args": {"path": other}, "deps": ["ok"]},
        {"name": "after", "tool": "fs.list", "args": {"path": docs}, "deps": ["escape"]},
    ]});
    let (_, v) = call(&mut cl, "workflow.start", &bad);
    let run = wait_for(&mut cl, v["id"].as_str().unwrap(), &["FAILED", "SUCCEEDED"]);
    assert_eq!(run["state"], "FAILED");
    assert_eq!(step(&run, "ok")["state"], "SUCCEEDED");
    assert_eq!(step(&run, "escape")["state"], "FAILED");
    assert_ne!(step(&run, "after")["state"], "SUCCEEDED");

    // Every tool call a workflow made went through the audit trail, outside calls as refused.
    let (_, audit) = call(&mut cl, "get.tools.audit", &json!({"limit": 50}));
    let rows = audit["records"].as_array().unwrap();
    assert!(rows
        .iter()
        .any(|r| r["outcome"] == "refused" && r["target"].as_str().unwrap().contains("jwf-")));
    assert!(rows.iter().filter(|r| r["outcome"] == "allowed").count() >= 3);

    // A retrying step keeps the run alive; the emergency stop cancels it and no new run is admitted.
    let slow = json!({"steps": [{"name": "again", "tool": "fs.list", "args": {"path": other}, "max_attempts": 3}]});
    let (_, v) = call(&mut cl, "workflow.start", &slow);
    let slow_id = v["id"].as_str().unwrap().to_string();
    let end = Instant::now() + Duration::from_secs(10);
    while step(&run_view(&mut cl, &slow_id), "again")["attempts"] == 0 {
        assert!(Instant::now() < end, "the first attempt never ended");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!matches!(
        run_view(&mut cl, &slow_id)["state"].as_str(),
        Some("FAILED" | "SUCCEEDED" | "CANCELLED")
    ));
    assert_eq!(call(&mut cl, "emergency.trip", &json!("test")).0, "OK");
    assert_eq!(
        wait_for(&mut cl, &slow_id, &["CANCELLED", "FAILED"])["state"],
        "CANCELLED"
    );
    assert_ne!(call(&mut cl, "workflow.start", &ok_flow).0, "OK");
    assert_eq!(call(&mut cl, "emergency.resume", &json!("")).0, "OK");

    drop(cl);
    drop(svc);
    core.shutdown();
}

#[test]
fn a_run_left_queued_by_a_restart_is_found_again_and_finished() {
    let data = tmp("rdata");
    let docs = tmp("rdocs");
    std::fs::write(docs.join("kept.txt"), "x").unwrap();

    // First life: a run is stored and the process "dies" before running anything.
    let core = start(&data);
    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    let id = core
        .workflow_store_only(&[json!({"name": "list", "tool": "fs.list", "args": {"path": docs}})])
        .unwrap();
    core.shutdown();
    drop(core);

    // Second life: starting the engines picks the run up from the database and finishes it.
    let core = start(&data);
    assert_eq!(
        core.resume_workflows().unwrap(),
        0,
        "without tools nothing is resumed"
    );
    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    assert_eq!(core.resume_workflows().unwrap(), 1);
    let ipc = tmp("ripc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let run = wait_for(&mut cl, &id, &["SUCCEEDED", "FAILED"]);
    assert_eq!(run["state"], "SUCCEEDED", "{run}");
    assert!(step(&run, "list")["result"]
        .as_str()
        .unwrap()
        .contains("kept.txt"));
    // A finished run is not resumed again.
    assert_eq!(core.resume_workflows().unwrap(), 0);
    drop(cl);
    drop(svc);
    core.shutdown();
}

/// Records what the owner would be told.
#[derive(Default)]
struct Rec {
    notices: Mutex<Vec<String>>,
}
impl Notifier for Rec {
    fn channel(&self) -> &str {
        "test"
    }
    fn notify(&self, _: &Incident) -> Result<(), String> {
        Ok(())
    }
    fn notice(&self, n: &Notice) -> Result<(), String> {
        self.notices
            .lock()
            .unwrap()
            .push(format!("{}|{}", n.kind, n.text));
        Ok(())
    }
}

fn start_noted(data: &Path, rec: Arc<Rec>) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start_with(c, Gate::default(), rec).unwrap()
}

#[test]
fn test_workflow_003_a_resumed_run_is_checked_again_against_what_is_allowed_now_and_the_owner_is_told(
) {
    let data = tmp("vdata");
    let docs = tmp("vdocs");
    let elsewhere = tmp("velse");
    std::fs::write(docs.join("kept.txt"), "x").unwrap();

    // First life: the run is stored while its folder is allowed, then the process dies.
    let core = start(&data);
    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    let id = core
        .workflow_store_only(&[json!({"name": "list", "tool": "fs.list", "args": {"path": docs}})])
        .unwrap();
    core.shutdown();
    drop(core);

    // Second life: the owner no longer allows that folder. The run is resumed but cannot touch it.
    let rec = Arc::new(Rec::default());
    let core = start_noted(&data, rec.clone());
    core.attach_tools(std::slice::from_ref(&elsewhere)).unwrap();
    assert_eq!(core.resume_workflows().unwrap(), 1);
    let ipc = tmp("vipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let run = wait_for(&mut cl, &id, &["SUCCEEDED", "FAILED"]);
    assert_eq!(run["state"], "FAILED", "{run}");
    assert!(
        !run.to_string().contains("kept.txt"),
        "the folder was listed anyway: {run}"
    );

    // The owner is told in fixed words, never with anything a step returned.
    let mut told = Vec::new();
    for _ in 0..50 {
        told = rec.notices.lock().unwrap().clone();
        if !told.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(told, ["workflow|A workflow failed"], "{told:?}");
    drop(cl);
    drop(svc);
    core.shutdown();
}

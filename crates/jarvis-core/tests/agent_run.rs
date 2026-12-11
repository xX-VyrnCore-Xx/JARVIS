//! Starting, watching and stopping an agent run (ADR-037), and the roles. Scripted model, real core.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{roles, Model, Turn, TOOLS};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jar-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn start(data: &Path, docs: Option<&Path>) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    if let Some(d) = docs {
        core.attach_tools(&[d.to_path_buf()]).unwrap();
    }
    core
}

struct Script(Mutex<Vec<String>>);
impl Script {
    fn new(r: &[String]) -> Arc<Script> {
        let mut v = r.to_vec();
        v.reverse();
        Arc::new(Script(Mutex::new(v)))
    }
}
impl Model for Script {
    fn next(&self, _: &str, _: &[Turn]) -> Result<String, JarvisError> {
        self.0.lock().unwrap().pop().ok_or_else(|| {
            JarvisError::new(
                jarvis_contracts::ErrorCode::CapabilityUnavailable,
                "no more",
            )
        })
    }
}

/// Holds the run at its first question until released.
struct Gated(AtomicBool, Arc<Script>, AtomicBool);
impl Model for Gated {
    fn next(&self, i: &str, t: &[Turn]) -> Result<String, JarvisError> {
        self.2.store(true, Ordering::SeqCst);
        while !self.0.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(10));
        }
        self.1.next(i, t)
    }
}

fn wait_for(core: &Core, f: impl Fn(&Value) -> bool) -> Value {
    let t0 = Instant::now();
    loop {
        let v = core.agent_status();
        if f(&v["run"]) {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(15), "timed out: {v}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn fin(t: &str) -> String {
    json!({"final": t}).to_string()
}

#[test]
fn a_run_needs_a_known_role_a_goal_and_the_tools_on_and_the_cloud_for_the_real_model() {
    let (data, docs) = (tmp("a-data"), tmp("a-docs"));
    let off = start(&tmp("a-off"), None);
    assert!(
        off.agent_start_with(Script::new(&[]), "programmer", "x")
            .is_err(),
        "tools off"
    );
    let core = start(&data, Some(&docs));
    assert!(core
        .agent_start_with(Script::new(&[]), "wizard", "x")
        .is_err());
    assert!(core
        .agent_start_with(Script::new(&[]), "programmer", "  ")
        .is_err());
    assert!(core
        .agent_start_with(Script::new(&[]), "programmer", &"x".repeat(4001))
        .is_err());
    assert!(
        core.agent_start("programmer", "x").is_err(),
        "no cloud model attached"
    );
    assert_eq!(core.agent_status()["cloud"], json!(false));
    assert_eq!(core.agent_status()["run"], Value::Null);
}

#[test]
fn a_run_goes_on_in_the_background_and_its_steps_can_be_watched() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    std::fs::write(docs.join("n.txt"), "hello").unwrap();
    let core = start(&data, Some(&docs));
    let m = Script::new(&[
        json!({"tool": "fs.list", "args": {"path": docs}}).to_string(),
        fin("all done"),
    ]);
    core.agent_start_with(m, "researcher", "look around")
        .unwrap();
    let v = wait_for(&core, |r| r["running"] == json!(false));
    assert_eq!(v["run"]["ending"], json!("done"));
    assert_eq!(v["run"]["answer"], json!("all done"));
    assert_eq!(v["run"]["steps"].as_array().unwrap().len(), 1);
    assert_eq!(v["run"]["steps"][0]["tool"], json!("fs.list"));
    // Nothing from this folder may go to the cloud model unless the owner switched it on.
    assert_eq!(v["run"]["steps"][0]["withheld"], json!(true));
}

#[test]
fn only_one_run_at_a_time_and_the_owner_can_stop_it() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let core = start(&data, Some(&docs));
    let gate = Arc::new(Gated(
        AtomicBool::new(false),
        Script::new(&[fin("never")]),
        AtomicBool::new(false),
    ));
    core.agent_start_with(gate.clone(), "researcher", "wait")
        .unwrap();
    assert!(
        core.agent_start_with(Script::new(&[]), "researcher", "again")
            .is_err(),
        "one at a time"
    );
    while !gate.2.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    core.agent_stop();
    gate.0.store(true, Ordering::SeqCst);
    let v = wait_for(&core, |r| r["running"] == json!(false));
    assert_eq!(v["run"]["ending"], json!("stopped"));
    // A new run can start once the last one ended.
    core.agent_start_with(Script::new(&[fin("ok")]), "researcher", "again")
        .unwrap();
    assert_eq!(
        wait_for(&core, |r| r["running"] == json!(false))["run"]["ending"],
        json!("done")
    );
}

#[test]
fn the_emergency_stop_ends_a_run() {
    let (data, docs) = (tmp("d-data"), tmp("d-docs"));
    let core = start(&data, Some(&docs));
    let gate = Arc::new(Gated(
        AtomicBool::new(false),
        Script::new(&[fin("never")]),
        AtomicBool::new(false),
    ));
    core.agent_start_with(gate.clone(), "researcher", "wait")
        .unwrap();
    while !gate.2.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    core.emergency_trip("test").unwrap();
    gate.0.store(true, Ordering::SeqCst);
    let v = wait_for(&core, |r| r["running"] == json!(false));
    assert_eq!(v["run"]["ending"], json!("stopped"), "{v}");
    assert!(
        core.agent_start_with(Script::new(&[]), "researcher", "x")
            .is_err(),
        "nothing starts while tripped"
    );
}

#[test]
fn the_roles_only_narrow_and_the_dangerous_ones_stay_narrow() {
    let rs = roles();
    let names: Vec<&str> = rs.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "programmer",
            "system",
            "researcher",
            "planner",
            "finance",
            "game_developer",
            "game_designer",
            "assistant",
            "cybersecurity"
        ]
    );
    let known: Vec<&str> = TOOLS.iter().map(|t| t.0).collect();
    for r in &rs {
        assert!(
            r.tools.iter().all(|t| known.contains(&t.as_str())),
            "{} has an unknown tool",
            r.name
        );
        assert!(!r.instruction.is_empty());
    }
    let tools = |n: &str| rs.iter().find(|r| r.name == n).unwrap().tools.clone();
    let reads = [
        "fs.list",
        "fs.read",
        "fs.search",
        "clock.now",
        "calc.eval",
        "text.stats",
        "unit.convert",
        "regex.test",
    ];
    assert!(tools("planner").is_empty());
    for n in ["finance", "cybersecurity"] {
        assert!(
            tools(n).iter().all(|t| reads.contains(&t.as_str())),
            "{n} is read-only"
        );
    }
    // The researcher only reads too; its one extra tool reads public web pages (ADR-038).
    assert!(tools("researcher")
        .iter()
        .all(|t| reads.contains(&t.as_str())
            || matches!(
                t.as_str(),
                "web.fetch" | "memory.search" | "calendar.list" | "ui.windows" | "ui.look"
            )));
    assert!(!tools("game_designer").contains(&"shell.run".to_string()));
    assert!(!tools("game_designer").contains(&"file.delete".to_string()));
    for n in [
        "finance",
        "cybersecurity",
        "planner",
        "researcher",
        "game_designer",
    ] {
        assert!(
            !tools(n).contains(&"shell.run".to_string()),
            "{n} runs no programs"
        );
    }
}

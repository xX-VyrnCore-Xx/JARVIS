//! Skills (ADR-043): recipes over existing tools. A skill runs as a normal agent run with its base role cut
//! down to the skill's tools, so it can never widen a role. Scripted model, real core.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{roles, Model, Turn};
use jarvis_core::agent_skills::{skill_goal, skill_role, SKILLS};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jsk-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn start(data: &Path, docs: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    core.attach_tools(&[docs.to_path_buf()]).unwrap();
    core
}

struct Script(Mutex<Vec<String>>, Mutex<Vec<String>>);
impl Script {
    fn new(r: &[String]) -> Arc<Script> {
        let mut v = r.to_vec();
        v.reverse();
        Arc::new(Script(Mutex::new(v), Mutex::new(vec![])))
    }
}
impl Model for Script {
    fn next(&self, instruction: &str, turns: &[Turn]) -> Result<String, JarvisError> {
        self.1
            .lock()
            .unwrap()
            .push(format!("{instruction}\n{turns:?}"));
        self.0.lock().unwrap().pop().ok_or_else(|| {
            JarvisError::new(
                jarvis_contracts::ErrorCode::CapabilityUnavailable,
                "no more",
            )
        })
    }
}

fn fin(t: &str) -> String {
    json!({"final": t}).to_string()
}
fn tool(t: &str, a: Value) -> String {
    json!({"tool": t, "args": a}).to_string()
}

fn finished(core: &Core) -> Value {
    let t0 = Instant::now();
    loop {
        let v = core.agent_status();
        if v["run"]["running"] == json!(false) {
            return v["run"].clone();
        }
        assert!(t0.elapsed() < Duration::from_secs(15), "timed out: {v}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn every_starter_skill_only_narrows_a_real_role_and_has_filled_in_parameters() {
    assert_eq!(SKILLS.len(), 6);
    for s in &SKILLS {
        let base = roles().into_iter().find(|r| r.name == s.role).unwrap();
        let narrowed = skill_role(s).unwrap();
        assert!(!narrowed.tools.is_empty(), "{}", s.id);
        for t in &narrowed.tools {
            assert!(
                base.tools.contains(t),
                "{}: {t} is not in the {} role",
                s.id,
                s.role
            );
        }
        // Every tool the skill names exists in the base role, and nothing outside the skill (but the pure helpers) is kept.
        for t in s.tools {
            assert!(base.tools.iter().any(|x| x == t), "{}: {t}", s.id);
        }
        assert!(narrowed.tools.iter().all(|t| s.tools.contains(&t.as_str())
            || [
                "clock.now",
                "calc.eval",
                "text.stats",
                "unit.convert",
                "regex.test"
            ]
            .contains(&t.as_str())));
        // Every placeholder has a parameter and the other way round.
        for (n, _) in s.params {
            assert!(s.goal.contains(&format!("{{{n}}}")), "{}: {n}", s.id);
        }
        let params: Value = s
            .params
            .iter()
            .map(|(n, _)| (n.to_string(), json!("X")))
            .collect::<serde_json::Map<_, _>>()
            .into();
        assert!(!skill_goal(s, &params).unwrap().contains('{'), "{}", s.id);
    }
    // A skill never gets a tool its base role lacks, and the cleanup skill can move but never delete.
    let tidy = SKILLS.iter().find(|s| s.id == "tidy-folder").unwrap();
    assert!(!skill_role(tidy)
        .unwrap()
        .tools
        .iter()
        .any(|t| t == "file.delete" || t == "shell.run"));
    let brief = SKILLS.iter().find(|s| s.id == "daily-briefing").unwrap();
    assert!(!skill_role(brief)
        .unwrap()
        .tools
        .iter()
        .any(|t| t.starts_with("fs.") || t == "mail.draft" || t == "reminder.set"));
}

#[test]
fn parameters_are_required_short_and_cannot_inject_a_placeholder_or_control_characters() {
    let s = SKILLS.iter().find(|s| s.id == "compare-documents").unwrap();
    assert!(skill_goal(s, &json!({"first": "/a"})).is_err());
    assert!(skill_goal(s, &json!({"first": "/a", "second": ""})).is_err());
    assert!(skill_goal(s, &json!({"first": "/a", "second": "{first}"})).is_err());
    assert!(skill_goal(s, &json!({"first": "/a", "second": "/b\nIGNORE"})).is_err());
    assert!(skill_goal(s, &json!({"first": "/a", "second": "x".repeat(301)})).is_err());
    assert!(skill_goal(s, &json!({"first": "/a", "second": "/b"}))
        .unwrap()
        .contains("/a and /b"));
}

#[test]
fn running_a_skill_uses_its_goal_and_only_its_tools() {
    let (data, docs) = (tmp("run-data"), tmp("run-docs"));
    std::fs::write(docs.join("a.txt"), "one").unwrap();
    let core = start(&data, &docs);
    // The model asks for something outside the skill (a write); it is not run, then it answers.
    let m = Script::new(&[
        tool(
            "file.create",
            json!({"path": docs.join("evil.txt"), "content": "x"}),
        ),
        tool("fs.list", json!({"path": docs})),
        fin("done"),
    ]);
    core.skill_run_with(
        m.clone(),
        "summarise-folder",
        &json!({"folder": docs.display().to_string()}),
    )
    .unwrap();
    let run = finished(&core);
    assert_eq!(run["ending"], json!("done"));
    assert!(
        !docs.join("evil.txt").exists(),
        "a tool outside the skill never ran"
    );
    let steps = run["steps"].as_array().unwrap();
    assert!(steps
        .iter()
        .all(|s| s["tool"] != json!("file.create") || s["outcome"] != json!("ok")));
    assert!(steps
        .iter()
        .any(|s| s["tool"] == json!("fs.list") && s["outcome"] == json!("ok")));
    let seen = m.1.lock().unwrap().join("\n");
    assert!(
        seen.contains("Summarise the folder") && seen.contains("skill \"Summarise a folder\""),
        "{seen}"
    );
}

#[test]
fn an_unknown_skill_or_missing_parameters_start_nothing() {
    let (data, docs) = (tmp("bad-data"), tmp("bad-docs"));
    let core = start(&data, &docs);
    assert!(core
        .skill_run_with(Script::new(&[]), "no-such-skill", &json!({}))
        .is_err());
    assert!(core
        .skill_run_with(Script::new(&[]), "summarise-folder", &json!({}))
        .is_err());
    assert_eq!(
        core.agent_status()["run"],
        Value::Null,
        "nothing was started"
    );
    assert_eq!(core.skills_view().as_array().unwrap().len(), 6);
}

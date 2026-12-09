//! Acting on windows for the agent (ADR-039, slice 8b-2): every action is an approval the owner sees in
//! plain words, is checked again just before it runs, is spaced out, and leaves no screen text in the audit.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{roles, Ending, Model, Role, Turn};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_tools::ui::{Action, Element, Ui, Window};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jaa-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

#[derive(Default)]
struct Shared {
    done: Mutex<Vec<(Instant, String)>>,
    /// When set, the "Save" button turns into another one: the screen changed after the owner was asked.
    swapped: AtomicBool,
}
struct Fake(Arc<Shared>);
impl Ui for Fake {
    fn windows(&self) -> Result<Vec<Window>, String> {
        let w = |id: &str, p: &str, t: &str, pid: u32| Window {
            id: id.into(),
            program: p.into(),
            title: t.into(),
            pid,
        };
        Ok(vec![
            w("100", "notepad", "plan.txt - Notepad", 1),
            w("200", "keepassxc", "Vault", 2),
            w("300", "jarvis-desktop", "JARVIS", 3),
        ])
    }
    fn tree(&self, _w: &str) -> Result<Vec<Element>, String> {
        let el = |id: &str, c: &str, n: &str| Element {
            id: id.into(),
            control: c.into(),
            name: n.into(),
            enabled: true,
            ..Element::default()
        };
        let mut pw = el("e3", "edit", "Password");
        pw.password = true;
        let save = if self.0.swapped.load(Ordering::SeqCst) {
            "Close without saving"
        } else {
            "Save"
        };
        Ok(vec![
            el("e1", "button", save),
            el("e2", "edit", "Text editor"),
            pw,
        ])
    }
    fn act(&self, w: &str, a: &Action, e: Option<&Element>) -> Result<(), String> {
        self.0.done.lock().unwrap().push((
            Instant::now(),
            format!("{w} {a:?} {:?}", e.map(|x| &x.name)),
        ));
        Ok(())
    }
}

fn start(data: &Path, docs: &Path) -> (Arc<Core>, Arc<Shared>) {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    core.attach_tools(&[docs.to_path_buf()]).unwrap();
    let sh = Arc::new(Shared::default());
    core.attach_ui(Arc::new(Fake(sh.clone())));
    (core, sh)
}

struct Script {
    replies: Mutex<Vec<String>>,
    seen: Mutex<Vec<Vec<Turn>>>,
}
impl Script {
    fn new(r: &[String]) -> Script {
        let mut r = r.to_vec();
        r.reverse();
        Script {
            replies: Mutex::new(r),
            seen: Mutex::new(vec![]),
        }
    }
    fn observed(&self) -> String {
        self.seen
            .lock()
            .unwrap()
            .last()
            .map(|t| {
                t.iter()
                    .filter_map(|x| match x {
                        Turn::Observation(o) => Some(o.clone()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }
}
impl Model for Script {
    fn next(&self, _i: &str, t: &[Turn]) -> Result<String, JarvisError> {
        self.seen.lock().unwrap().push(t.to_vec());
        self.replies.lock().unwrap().pop().ok_or_else(|| {
            JarvisError::new(
                jarvis_contracts::ErrorCode::CapabilityUnavailable,
                "no more replies",
            )
        })
    }
}
fn tool(t: &str, a: serde_json::Value) -> String {
    json!({"tool": t, "args": a}).to_string()
}
fn fin(t: &str) -> String {
    json!({"final": t}).to_string()
}
fn role(name: &str) -> Role {
    roles().into_iter().find(|r| r.name == name).unwrap()
}
fn go(core: &Core, m: &Script) -> jarvis_core::agent_loop::Report {
    core.agent_run(
        m,
        &role("programmer"),
        "work in my editor",
        &AtomicBool::new(false),
        &|_| true,
    )
    .unwrap()
}

/// The owner: answers up to `n` approvals, remembers what each one said, and may do something first.
fn owner(
    core: Arc<Core>,
    grants: Vec<bool>,
    before: Option<Arc<Shared>>,
) -> std::thread::JoinHandle<Vec<String>> {
    std::thread::spawn(move || {
        let mut seen = vec![];
        for g in grants {
            for _ in 0..400 {
                if let Some(p) = core.pending_approvals().unwrap().first() {
                    seen.push(p.summary.clone());
                    if let Some(s) = &before {
                        s.swapped.store(true, Ordering::SeqCst);
                    }
                    core.decide_approval(&p.id, g).unwrap();
                    break;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
        }
        seen
    })
}

#[test]
fn a_button_press_waits_for_the_owner_and_runs_only_after_a_grant() {
    let (data, docs) = (tmp("a-data"), tmp("a-docs"));
    let (core, sh) = start(&data, &docs);
    let m = Script::new(&[
        tool("ui.invoke", json!({"window": "100", "element": "e1"})),
        fin("pressed"),
    ]);
    let o = owner(core.clone(), vec![true], None);
    let r = go(&core, &m);
    let said = o.join().unwrap();
    assert_eq!(r.ending, Ending::Done, "{}", r.reason);
    assert_eq!(r.steps[0].outcome, "ok", "{:?}", r.steps[0]);
    assert_eq!(sh.done.lock().unwrap().len(), 1);
    assert!(
        said[0].contains("notepad") && said[0].contains("Save") && said[0].contains("Press"),
        "the owner is told what, where: {}",
        said[0]
    );
    assert!(said[0].chars().count() <= 300);
    // What the model learns is only that it was done.
    assert!(m.observed().contains("<untrusted-data tool=\"ui.invoke\">"));
    assert!(!m.observed().contains("Vault"));
}

#[test]
fn a_declined_action_does_nothing() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    let (core, sh) = start(&data, &docs);
    let m = Script::new(&[
        tool(
            "ui.type",
            json!({"window": "100", "element": "e2", "text": "hello"}),
        ),
        fin("x"),
    ]);
    let o = owner(core.clone(), vec![false], None);
    let r = go(&core, &m);
    let said = o.join().unwrap();
    assert_eq!(r.steps[0].outcome, "declined");
    assert!(sh.done.lock().unwrap().is_empty());
    assert!(
        said[0].contains("hello") && said[0].contains("Text editor"),
        "{}",
        said[0]
    );
}

#[test]
fn if_the_screen_changed_after_the_owner_was_asked_nothing_is_done() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let (core, sh) = start(&data, &docs);
    let m = Script::new(&[
        tool("ui.invoke", json!({"window": "100", "element": "e1"})),
        fin("x"),
    ]);
    // The "Save" button becomes "Close without saving" just before the owner says yes.
    let o = owner(core.clone(), vec![true], Some(sh.clone()));
    let r = go(&core, &m);
    o.join().unwrap();
    assert_ne!(r.steps[0].outcome, "ok");
    assert!(
        sh.done.lock().unwrap().is_empty(),
        "the approved action was not the one on screen"
    );
}

#[test]
fn refused_targets_never_even_ask_the_owner() {
    let (data, docs) = (tmp("d-data"), tmp("d-docs"));
    let (core, sh) = start(&data, &docs);
    let m = Script::new(&[
        tool("ui.invoke", json!({"window": "200", "element": "e1"})),
        tool("ui.invoke", json!({"window": "300", "element": "e1"})),
        tool(
            "ui.type",
            json!({"window": "100", "element": "e3", "text": "x"}),
        ),
        tool("ui.key", json!({"window": "100", "keys": "Alt+F4"})),
        tool("ui.invoke", json!({"window": "0xdead", "element": "e1"})),
        fin("x"),
    ]);
    let r = go(&core, &m);
    assert_eq!(r.steps.len(), 5);
    assert!(r.steps.iter().all(|s| s.outcome != "ok"), "{:?}", r.steps);
    assert!(core.pending_approvals().unwrap().is_empty());
    assert!(sh.done.lock().unwrap().is_empty());
}

#[test]
fn only_the_roles_that_may_act_have_the_action_tools() {
    for (name, may) in [
        ("programmer", true),
        ("system", true),
        ("game_developer", true),
        ("researcher", false),
        ("game_designer", false),
        ("finance", false),
        ("cybersecurity", false),
        ("planner", false),
    ] {
        let r = role(name);
        for t in ["ui.invoke", "ui.type", "ui.key"] {
            assert_eq!(r.tools.iter().any(|x| x == t), may, "{name} {t}");
        }
    }
}

#[test]
fn actions_are_spaced_out_and_the_audit_keeps_no_window_or_typed_text() {
    let (data, docs) = (tmp("e-data"), tmp("e-docs"));
    let (core, sh) = start(&data, &docs);
    let m = Script::new(&[
        tool(
            "ui.type",
            json!({"window": "100", "element": "e2", "text": "secret-plan-42"}),
        ),
        tool("ui.key", json!({"window": "100", "keys": "enter"})),
        fin("done"),
    ]);
    let o = owner(core.clone(), vec![true, true], None);
    let r = go(&core, &m);
    o.join().unwrap();
    assert_eq!(r.ending, Ending::Done, "{}", r.reason);
    let done = sh.done.lock().unwrap();
    assert_eq!(done.len(), 2);
    assert!(
        done[1].0.duration_since(done[0].0) >= Duration::from_millis(300),
        "at least 300 ms between two actions"
    );
    let audit = core.tool_audit_view(50).unwrap().to_string();
    for leak in ["secret-plan-42", "plan.txt", "Text editor", "Vault"] {
        assert!(!audit.contains(leak), "{leak} in the audit: {audit}");
    }
    assert!(
        audit.contains("ui.type") && audit.contains("notepad"),
        "{audit}"
    );
}

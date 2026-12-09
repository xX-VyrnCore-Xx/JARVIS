//! Acting on windows for the agent (ADR-039, slice 8b-2): every action is an approval the owner sees in
//! plain words, is checked again just before it runs, is spaced out, and leaves no screen text in the audit.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{roles, Ending, Model, Role, Turn};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_tools::ui::{Action, Element, Ui, Window};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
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
    /// What the owner's idle time reads, one value per question; the last one repeats. Empty: unknown.
    idle: Mutex<Vec<u64>>,
    /// Frames shown and frames taken down; and whether one was up at the moment an action ran.
    framed: AtomicUsize,
    unframed: AtomicUsize,
    frame_up_at_act: AtomicBool,
}
struct Gone(Arc<Shared>);
impl Drop for Gone {
    fn drop(&mut self) {
        self.0.unframed.fetch_add(1, Ordering::SeqCst);
    }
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
    fn owner_idle_ms(&self) -> Option<u64> {
        let mut v = self.0.idle.lock().unwrap();
        match v.len() {
            0 => None,
            1 => Some(v[0]),
            _ => Some(v.remove(0)),
        }
    }
    fn frame(&self, _w: &str) -> Option<Box<dyn Send>> {
        self.0.framed.fetch_add(1, Ordering::SeqCst);
        Some(Box::new(Gone(self.0.clone())))
    }
    fn act(&self, w: &str, a: &Action, e: Option<&Element>) -> Result<(), String> {
        if self.0.framed.load(Ordering::SeqCst) > self.0.unframed.load(Ordering::SeqCst) {
            self.0.frame_up_at_act.store(true, Ordering::SeqCst);
        }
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

#[test]
fn an_action_waits_while_the_owner_is_using_the_keyboard_or_mouse() {
    let (data, docs) = (tmp("f-data"), tmp("f-docs"));
    let (core, sh) = start(&data, &docs);
    // Touched 0.1 s ago, then 0.2 s ago, then idle for 3 s: the action waits for the third answer.
    *sh.idle.lock().unwrap() = vec![100, 200, 3_000];
    let m = Script::new(&[
        tool("ui.key", json!({"window": "100", "keys": "Enter"})),
        fin("done"),
    ]);
    let o = owner(core.clone(), vec![true], None);
    let t = Instant::now();
    let r = go(&core, &m);
    o.join().unwrap();
    assert_eq!(r.steps[0].outcome, "ok", "{:?}", r.steps[0]);
    assert!(
        t.elapsed() >= Duration::from_millis(150),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(sh.done.lock().unwrap().len(), 1);
}

#[test]
fn an_owner_who_never_stops_working_makes_the_action_fail_instead_of_fighting_for_the_cursor() {
    let (data, docs) = (tmp("g-data"), tmp("g-docs"));
    let (core, sh) = start(&data, &docs);
    core.set_ui_owner_wait(Duration::from_millis(400));
    *sh.idle.lock().unwrap() = vec![0];
    let m = Script::new(&[
        tool("ui.key", json!({"window": "100", "keys": "Enter"})),
        fin("x"),
    ]);
    let o = owner(core.clone(), vec![true], None);
    let r = go(&core, &m);
    o.join().unwrap();
    assert_ne!(r.steps[0].outcome, "ok");
    assert!(
        r.steps[0].shown.contains("keyboard or mouse"),
        "{}",
        r.steps[0].shown
    );
    assert!(sh.done.lock().unwrap().is_empty());
}

#[test]
fn the_emergency_stop_ends_a_running_agent_and_cancels_what_it_was_waiting_for() {
    let (data, docs) = (tmp("h-data"), tmp("h-docs"));
    let (core, sh) = start(&data, &docs);
    let m = Arc::new(Script::new(&[
        tool("ui.invoke", json!({"window": "100", "element": "e1"})),
        fin("x"),
    ]));
    // The real way a run is started, so that the owner's stop reaches it.
    core.agent_start_with(m, "programmer", "work in my editor")
        .unwrap();
    for _ in 0..400 {
        if !core.pending_approvals().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!core.pending_approvals().unwrap().is_empty());
    // The kill key trips the emergency stop.
    core.emergency_trip("kill key").unwrap();
    let mut view = core.agent_status();
    for _ in 0..200 {
        if view["run"]["running"] == json!(false) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        view = core.agent_status();
    }
    assert_eq!(view["run"]["running"], json!(false), "{view}");
    assert_eq!(view["run"]["ending"], json!("stopped"), "{view}");
    assert!(sh.done.lock().unwrap().is_empty());
    assert!(
        core.pending_approvals().unwrap().is_empty(),
        "nothing is left to be granted later"
    );
}

#[test]
fn the_owner_can_add_programs_the_agent_never_looks_at_or_acts_on_and_taking_one_off_asks() {
    let (data, docs) = (tmp("i-data"), tmp("i-docs"));
    let (core, sh) = start(&data, &docs);
    // Adding only narrows what an agent may do: no approval, in force at once, shown in the status.
    let r = core.ui_deny("Notepad", true).unwrap();
    assert!(r["approval"].is_null(), "{r}");
    assert_eq!(
        core.tools_status().unwrap()["ui_denied"],
        json!(["notepad"])
    );
    let m = Script::new(&[
        tool("ui.windows", json!({})),
        tool("ui.invoke", json!({"window": "100", "element": "e1"})),
        fin("x"),
    ]);
    let r = go(&core, &m);
    assert!(
        !r.steps[0].shown.contains("notepad"),
        "{}",
        r.steps[0].shown
    );
    assert_ne!(r.steps[1].outcome, "ok");
    assert!(core.pending_approvals().unwrap().is_empty());
    assert!(sh.done.lock().unwrap().is_empty());
    // Taking it off widens access: an approval, and nothing changes before the grant.
    let r = core.ui_deny("notepad", false).unwrap();
    assert!(r["approval"].is_string());
    assert_eq!(
        core.tools_status().unwrap()["ui_denied"],
        json!(["notepad"])
    );
    owner(core.clone(), vec![true], None).join().unwrap();
    assert_eq!(core.tools_status().unwrap()["ui_denied"], json!([]));
    let m = Script::new(&[tool("ui.windows", json!({})), fin("x")]);
    assert!(go(&core, &m).steps[0].shown.contains("notepad"));
}

#[test]
fn only_plain_program_names_are_accepted_and_the_built_in_list_cannot_be_taken_off() {
    let (data, docs) = (tmp("j-data"), tmp("j-docs"));
    let (core, _sh) = start(&data, &docs);
    for bad in [
        "",
        "  ",
        "a/b",
        "..\\x",
        "..",
        ".hidden",
        "x".repeat(61).as_str(),
        "a\u{0}b",
    ] {
        assert!(core.ui_deny(bad, true).is_err(), "{bad:?}");
    }
    // A program name may have a space or a dot in it, like the real ones.
    core.ui_deny(" Some App ", true).unwrap();
    assert_eq!(
        core.tools_status().unwrap()["ui_denied"],
        json!(["some app"])
    );
    // A built-in program is always refused: adding it is harmless, taking it off is not possible.
    assert!(core.ui_deny("keepassxc", false).is_err());
    assert!(core.ui_deny("KeePassXC", false).is_err());
}

#[test]
fn a_frame_is_shown_around_the_window_during_an_approved_action_and_taken_down_after() {
    let (data, docs) = (tmp("f-data"), tmp("f-docs"));
    let (core, sh) = start(&data, &docs);
    let m = Script::new(&[
        tool("ui.invoke", json!({"window": "100", "element": "e1"})),
        tool("ui.invoke", json!({"window": "100", "element": "e1"})),
        fin("done"),
    ]);
    // The first action is granted, the second is refused: a refused action shows no frame.
    let o = owner(core.clone(), vec![true, false], None);
    let _ = go(&core, &m);
    o.join().unwrap();
    assert_eq!(
        sh.framed.load(Ordering::SeqCst),
        1,
        "one frame, for the granted action only"
    );
    assert_eq!(
        sh.unframed.load(Ordering::SeqCst),
        1,
        "and it is taken down afterwards"
    );
    assert!(
        sh.frame_up_at_act.load(Ordering::SeqCst),
        "the frame was up when the action ran"
    );
}

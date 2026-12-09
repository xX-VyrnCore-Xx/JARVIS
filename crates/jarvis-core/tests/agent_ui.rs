//! Looking at windows for the agent (ADR-039, slice 8a): the owner's switch for sending screen text to the
//! cloud model, the taint rule, refused programs and the audit. A fake UI Automation stands in for Windows.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{roles, Ending, Model, Role, Turn, KEPT_LOCAL};
use jarvis_core::policy::Gate;
use jarvis_core::web::WebNet;
use jarvis_core::{Core, CoreConfig};
use jarvis_tools::ui::{Element, Ui, Window};
use jarvis_tools::web::{Resolver, Response, Transport, Url};
use serde_json::json;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jau-{}-{tag}", std::process::id()));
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
    core.attach_ui(Arc::new(Fake));
    core
}

struct Fake;
impl Ui for Fake {
    fn windows(&self) -> Result<Vec<Window>, String> {
        let w = |id: &str, p: &str, t: &str| Window {
            id: id.into(),
            program: p.into(),
            title: t.into(),
            pid: 1,
        };
        Ok(vec![
            w("100", "notepad", "plan.txt - Notepad"),
            w("200", "keepassxc", "Vault"),
        ])
    }
    fn tree(&self, _w: &str) -> Result<Vec<Element>, String> {
        let mut pw = Element {
            id: "e2".into(),
            control: "edit".into(),
            name: "Password".into(),
            enabled: true,
            ..Element::default()
        };
        pw.password = true;
        pw.text = Some("hunter2".into());
        let mut doc = Element {
            id: "e1".into(),
            control: "edit".into(),
            name: "Text editor".into(),
            enabled: true,
            ..Element::default()
        };
        doc.text = Some("launch codes: 0000".into());
        Ok(vec![doc, pw])
    }
}

struct Names;
impl Resolver for Names {
    fn resolve(&self, _h: &str) -> Result<Vec<IpAddr>, String> {
        Ok(vec!["93.184.216.34".parse().unwrap()])
    }
}
struct Net;
impl Transport for Net {
    fn get(&self, _u: &Url, _ip: IpAddr, _m: usize) -> Result<Response, String> {
        Ok(Response {
            status: 200,
            content_type: Some("text/plain".into()),
            body: b"page".to_vec(),
            location: None,
        })
    }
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
                    .filter_map(|x| {
                        if let Turn::Observation(o) = x {
                            Some(o.clone())
                        } else {
                            None
                        }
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
fn programmer() -> Role {
    roles()
        .into_iter()
        .find(|r| r.name == "programmer")
        .unwrap()
}
fn go(core: &Core, m: &Script) -> jarvis_core::agent_loop::Report {
    core.agent_run(
        m,
        &programmer(),
        "look at my editor",
        &AtomicBool::new(false),
        &|_| true,
    )
    .unwrap()
}
fn owner(core: Arc<Core>, grant: bool) -> std::thread::JoinHandle<usize> {
    std::thread::spawn(move || {
        for _ in 0..400 {
            if let Some(p) = core.pending_approvals().unwrap().first() {
                core.decide_approval(&p.id, grant).unwrap();
                return 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        0
    })
}

#[test]
fn the_screen_text_is_kept_from_the_cloud_model_until_the_owner_allows_it() {
    let (data, docs) = (tmp("a-data"), tmp("a-docs"));
    let core = start(&data, &docs);
    let m = Script::new(&[
        tool("ui.windows", json!({})),
        tool("ui.look", json!({"window": "100"})),
        fin("done"),
    ]);
    let r = go(&core, &m);
    assert_eq!(r.ending, Ending::Done, "{}", r.reason);
    assert!(
        r.steps.iter().all(|s| s.withheld),
        "the switch is off by default"
    );
    assert!(
        m.observed().contains(KEPT_LOCAL) && !m.observed().contains("launch codes"),
        "{}",
        m.observed()
    );
    // The owner sees everything, with the password hidden and the refused program unlisted.
    let shown: String = r.steps.iter().map(|s| s.shown.clone()).collect();
    assert!(shown.contains("plan.txt - Notepad") && shown.contains("launch codes: 0000"));
    assert!(
        shown.contains("[password field]")
            && !shown.contains("hunter2")
            && !shown.contains("keepassxc")
    );
}

#[test]
fn turning_the_switch_on_needs_an_approval_and_then_the_model_sees_the_text_as_untrusted_data() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    let core = start(&data, &docs);
    assert!(!core.screen_cloud_ok());
    let r = core.ui_cloud(true).unwrap();
    assert!(r["approval"].is_string());
    assert!(!core.screen_cloud_ok(), "nothing changed before the grant");
    owner(core.clone(), true).join().unwrap();
    assert!(core.screen_cloud_ok());
    assert_eq!(core.tools_status().unwrap()["screen_cloud"], json!(true));
    let m = Script::new(&[tool("ui.look", json!({"window": "100"})), fin("done")]);
    let rep = go(&core, &m);
    assert!(!rep.steps[0].withheld);
    let seen = m.observed();
    assert!(
        seen.contains("<untrusted-data tool=\"ui.look\">") && seen.contains("launch codes: 0000"),
        "{seen}"
    );
    assert!(!seen.contains("hunter2"));
    // Off again at once, no approval.
    core.ui_cloud(false).unwrap();
    assert!(!core.screen_cloud_ok());
}

#[test]
fn a_refused_program_or_an_unlisted_window_is_not_looked_at() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let core = start(&data, &docs);
    let m = Script::new(&[
        tool("ui.look", json!({"window": "200"})),
        tool("ui.look", json!({"window": "0xdead"})),
        fin("x"),
    ]);
    let r = go(&core, &m);
    assert_eq!(r.steps.len(), 2);
    assert!(
        r.steps.iter().all(|s| s.outcome != "ok"),
        "{:?}",
        r.steps.iter().map(|s| &s.outcome).collect::<Vec<_>>()
    );
    assert!(!r.steps[0].shown.contains("Vault"));
}

#[test]
fn what_an_agent_saw_on_the_screen_makes_every_web_read_ask() {
    let (data, docs) = (tmp("d-data"), tmp("d-docs"));
    let core = start(&data, &docs);
    core.attach_web(Arc::new(WebNet {
        resolver: Arc::new(Names),
        transport: Arc::new(Net),
    }));
    let o = owner(core.clone(), true);
    core.web_host("example.com", true).unwrap();
    o.join().unwrap();
    core.ui_cloud(true).unwrap();
    owner(core.clone(), true).join().unwrap();
    let m = Script::new(&[
        tool("web.fetch", json!({"url": "https://example.com/before"})),
        tool("ui.look", json!({"window": "100"})),
        tool("web.fetch", json!({"url": "https://example.com/after"})),
        fin("done"),
    ]);
    let o = owner(core.clone(), false);
    let r = go(&core, &m);
    assert_eq!(
        o.join().unwrap(),
        1,
        "only the read after the screen was seen asked"
    );
    assert_eq!(r.steps[2].outcome, "declined");
}

#[test]
fn with_the_switch_off_looking_does_not_taint_because_the_model_saw_nothing() {
    let (data, docs) = (tmp("e-data"), tmp("e-docs"));
    let core = start(&data, &docs);
    core.attach_web(Arc::new(WebNet {
        resolver: Arc::new(Names),
        transport: Arc::new(Net),
    }));
    let o = owner(core.clone(), true);
    core.web_host("example.com", true).unwrap();
    o.join().unwrap();
    let m = Script::new(&[
        tool("ui.look", json!({"window": "100"})),
        tool("web.fetch", json!({"url": "https://example.com/x"})),
        fin("done"),
    ]);
    let r = go(&core, &m);
    assert_eq!(r.steps[1].outcome, "ok");
    assert!(core.pending_approvals().unwrap().is_empty());
}

#[test]
fn the_audit_keeps_the_tool_and_the_outcome_never_a_title_or_screen_text() {
    let (data, docs) = (tmp("f-data"), tmp("f-docs"));
    let core = start(&data, &docs);
    let m = Script::new(&[
        tool("ui.windows", json!({})),
        tool("ui.look", json!({"window": "100"})),
        fin("done"),
    ]);
    go(&core, &m);
    let audit = core.tool_audit_view(50).unwrap().to_string();
    assert!(audit.contains("ui.look"), "{audit}");
    for never in ["plan.txt", "Notepad", "launch codes", "hunter2", "Vault"] {
        assert!(!audit.contains(never), "{never} in {audit}");
    }
}

#[test]
fn without_a_helper_the_tools_say_so_and_only_the_right_roles_have_them() {
    let (data, docs) = (tmp("g-data"), tmp("g-docs"));
    let mut c = CoreConfig::new(&data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    let r = go(
        &core,
        &Script::new(&[tool("ui.windows", json!({})), fin("x")]),
    );
    assert_eq!(r.steps[0].outcome, "capability_unavailable");
    for role in roles() {
        let has = role.tools.iter().any(|t| t.starts_with("ui."));
        let allowed = matches!(
            role.name.as_str(),
            "programmer" | "system" | "game_developer" | "researcher" | "game_designer"
        );
        assert_eq!(has, allowed, "{}", role.name);
    }
}

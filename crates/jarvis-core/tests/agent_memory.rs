//! Memory the agent may read (slice 10-1): read-only, kept from the cloud model unless the owner approved
//! the switch, sensitive items never offered, and a run that was shown memory counts as having seen local data.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{roles, Ending, Model, Role, Turn};
use jarvis_core::policy::Gate;
use jarvis_core::web::WebNet;
use jarvis_core::{Core, CoreConfig};
use jarvis_memory::{Candidate, MemType, Memory, Sensitivity};
use jarvis_tools::web::{Resolver, Response, Transport, Url};
use serde_json::json;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jam-{}-{tag}", std::process::id()));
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

struct Names;
impl Resolver for Names {
    fn resolve(&self, _host: &str) -> Result<Vec<IpAddr>, String> {
        Ok(vec!["93.184.216.34".parse().unwrap()])
    }
}
#[derive(Default)]
struct Net {
    asked: Mutex<Vec<String>>,
}
impl Transport for Net {
    fn get(&self, url: &Url, _ip: IpAddr, _max: usize) -> Result<Response, String> {
        self.asked.lock().unwrap().push(url.as_string());
        Ok(Response {
            status: 200,
            content_type: Some("text/html".into()),
            body: b"<h1>Docs</h1><p>The answer is 42.</p>".to_vec(),
            location: None,
        })
    }
}
fn with_web(core: &Core) -> Arc<Net> {
    let net = Arc::new(Net::default());
    core.attach_web(Arc::new(WebNet {
        resolver: Arc::new(Names),
        transport: net.clone(),
    }));
    net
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
    fn last_seen(&self) -> String {
        let s = self.seen.lock().unwrap();
        s.last()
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
fn fetch(url: &str) -> String {
    tool("web.fetch", json!({ "url": url }))
}
fn fin(t: &str) -> String {
    json!({"final": t}).to_string()
}
fn researcher() -> Role {
    roles()
        .into_iter()
        .find(|r| r.name == "researcher")
        .unwrap()
}
fn go(core: &Core, m: &Script, may: &dyn Fn(&str) -> bool) -> jarvis_core::agent_loop::Report {
    core.agent_run(
        m,
        &researcher(),
        "find the answer",
        &AtomicBool::new(false),
        may,
    )
    .unwrap()
}
/// The owner: waits for a request, records what it said, decides.
fn owner(core: Arc<Core>, grant: bool) -> std::thread::JoinHandle<Vec<String>> {
    std::thread::spawn(move || {
        let mut summaries = vec![];
        for _ in 0..400 {
            if let Some(p) = core.pending_approvals().unwrap().first() {
                summaries.push(p.summary.clone());
                core.decide_approval(&p.id, grant).unwrap();
                return summaries;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        summaries
    })
}
fn list_host(core: &Arc<Core>, host: &str) {
    let o = owner(core.clone(), true);
    core.web_host(host, true).unwrap();
    o.join().unwrap();
}

fn remember(core: &Core, body: &str, sens: Sensitivity) {
    Memory::new(core.store(), &["user"])
        .propose(
            &Candidate {
                kind: MemType::Semantic,
                scope: "owner".into(),
                actor: "owner".into(),
                body: body.into(),
                source: "user:chat".into(),
                confidence: 80,
                sensitivity: sens,
            },
            jarvis_contracts::now_unix_ms(),
        )
        .unwrap();
}
fn search(q: &str) -> String {
    tool("memory.search", json!({ "query": q }))
}
fn switch_on(core: &Arc<Core>) {
    let o = owner(core.clone(), true);
    core.memory_cloud(true).unwrap();
    o.join().unwrap();
}
fn role_named(n: &str) -> Role {
    roles().into_iter().find(|r| r.name == n).unwrap()
}

#[test]
fn memory_is_kept_from_the_model_by_default_but_shown_to_the_owner() {
    let (data, docs) = (tmp("a-data"), tmp("a-docs"));
    let core = start(&data, &docs);
    remember(&core, "The owner likes strong coffee", Sensitivity::Normal);
    let m = Script::new(&[search("coffee"), fin("ok")]);
    let r = go(&core, &m, &|_| true);
    assert_eq!(r.ending, Ending::Done, "{}", r.reason);
    assert_eq!(r.steps[0].outcome, "ok");
    assert!(r.steps[0].withheld, "memory stays local unless switched on");
    assert!(r.steps[0].shown.contains("strong coffee"));
    assert!(!m.last_seen().contains("coffee"), "{}", m.last_seen());
    assert!(!core.memory_cloud_ok());
}

#[test]
fn the_switch_needs_the_owner_and_a_refusal_leaves_it_off() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    let core = start(&data, &docs);
    let o = owner(core.clone(), false);
    let r = core.memory_cloud(true).unwrap();
    assert!(r["summary"].as_str().unwrap().contains("memory"));
    let said = o.join().unwrap();
    assert_eq!(said.len(), 1);
    assert!(!core.memory_cloud_ok(), "declined: still off");
    switch_on(&core);
    assert!(core.memory_cloud_ok());
    // Turning it off needs no approval.
    core.memory_cloud(false).unwrap();
    assert!(!core.memory_cloud_ok());
}

#[test]
fn with_the_switch_on_the_model_sees_normal_memory_wrapped_as_data_and_never_sensitive_items() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let core = start(&data, &docs);
    remember(&core, "The owner likes strong coffee", Sensitivity::Normal);
    remember(
        &core,
        "Coffee shop door code is 4711",
        Sensitivity::Sensitive,
    );
    switch_on(&core);
    let m = Script::new(&[search("coffee"), fin("ok")]);
    let r = go(&core, &m, &|_| false);
    assert!(!r.steps[0].withheld, "the memory switch is its own");
    let seen = m.last_seen();
    assert!(
        seen.contains("<untrusted-data tool=\"memory.search\">") && seen.contains("strong coffee"),
        "{seen}"
    );
    assert!(!seen.contains("4711") && !r.steps[0].shown.contains("4711"));
}

#[test]
fn a_role_without_the_tool_cannot_use_it_and_the_audit_keeps_no_query() {
    let (data, docs) = (tmp("d-data"), tmp("d-docs"));
    let core = start(&data, &docs);
    remember(&core, "The owner likes strong coffee", Sensitivity::Normal);
    let m = Script::new(&[search("coffee"), search("coffee")]);
    let r = core
        .agent_run(
            &m,
            &role_named("finance"),
            "x",
            &AtomicBool::new(false),
            &|_| true,
        )
        .unwrap();
    assert!(r.steps.is_empty(), "finance has no memory tool");
    let m = Script::new(&[search("secret-query-77"), fin("ok")]);
    go(&core, &m, &|_| true);
    let audit = core.tool_audit_view(50).unwrap().to_string();
    assert!(audit.contains("memory.search"), "{audit}");
    assert!(!audit.contains("secret-query-77"), "{audit}");
}

#[test]
fn memory_shown_to_the_model_counts_as_local_data_so_a_listed_web_host_asks_again() {
    let (data, docs) = (tmp("e-data"), tmp("e-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    list_host(&core, "example.com");
    remember(&core, "The owner likes strong coffee", Sensitivity::Normal);
    switch_on(&core);
    let m = Script::new(&[
        search("coffee"),
        fetch("https://example.com/after?d=strong-coffee"),
        fin("done"),
    ]);
    let o = owner(core.clone(), false);
    let r = go(&core, &m, &|_| true);
    assert_eq!(o.join().unwrap().len(), 1, "the read asked");
    assert_eq!(r.steps[1].outcome, "declined");
    assert!(net.asked.lock().unwrap().is_empty());
    // With the switch off the model saw nothing, so a listed host is still read without asking.
    core.memory_cloud(false).unwrap();
    let m = Script::new(&[
        search("coffee"),
        fetch("https://example.com/x"),
        fin("done"),
    ]);
    let r = go(&core, &m, &|_| true);
    assert_eq!(r.steps[1].outcome, "ok", "{:?}", r.steps[1]);
}

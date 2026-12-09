//! Web reading for the agent (ADR-038, slice 7a): exact address asked first, the owner's host list,
//! the taint rule, the limits, the audit. A fake resolver and transport stand in for the network.
use jarvis_contracts::JarvisError;
use jarvis_core::agent_loop::{roles, Ending, Model, Role, Turn};
use jarvis_core::policy::Gate;
use jarvis_core::web::WebNet;
use jarvis_core::{Core, CoreConfig};
use jarvis_tools::web::{Resolver, Response, Transport, Url};
use serde_json::json;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jaw-{}-{tag}", std::process::id()));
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
fn hosts(core: &Core) -> Vec<String> {
    core.tools_status().unwrap()["web_hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h.as_str().unwrap().to_string())
        .collect()
}
fn list_host(core: &Arc<Core>, host: &str) {
    let o = owner(core.clone(), true);
    core.web_host(host, true).unwrap();
    o.join().unwrap();
}

#[test]
fn a_host_not_on_the_list_asks_with_the_exact_address_and_reads_only_after_the_grant() {
    let (data, docs) = (tmp("a-data"), tmp("a-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    let m = Script::new(&[
        fetch("https://Example.com/guide?page=2#top"),
        fin("it is 42"),
    ]);
    let o = owner(core.clone(), true);
    let r = go(&core, &m, &|_| true);
    let said = o.join().unwrap();
    assert_eq!(r.ending, Ending::Done, "{}", r.reason);
    assert_eq!(
        said,
        ["Read the web page https://example.com/guide?page=2"],
        "the owner saw the exact address"
    );
    assert_eq!(
        *net.asked.lock().unwrap(),
        ["https://example.com/guide?page=2"]
    );
    let seen = m.last_seen();
    assert!(
        seen.contains("<untrusted-data tool=\"web.fetch\">") && seen.contains("The answer is 42."),
        "{seen}"
    );
    assert_eq!(r.steps[0].by, "researcher");
}

#[test]
fn a_declined_read_fetches_nothing_and_the_model_is_told() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    let m = Script::new(&[fetch("https://example.com/x"), fin("could not")]);
    let o = owner(core.clone(), false);
    let r = go(&core, &m, &|_| true);
    o.join().unwrap();
    assert_eq!(r.steps[0].outcome, "declined");
    assert!(net.asked.lock().unwrap().is_empty());
}

#[test]
fn a_listed_host_is_read_without_asking_in_a_run_that_has_seen_nothing_local() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    list_host(&core, "example.com");
    let m = Script::new(&[
        fetch("https://example.com/a"),
        fetch("https://example.com/b"),
        fin("done"),
    ]);
    let r = go(&core, &m, &|_| true);
    assert_eq!(r.ending, Ending::Done, "{}", r.reason);
    assert!(
        core.pending_approvals().unwrap().is_empty(),
        "nothing was asked"
    );
    assert_eq!(net.asked.lock().unwrap().len(), 2);
    // Another host is not covered.
    let m = Script::new(&[fetch("https://other.org/a"), fin("x")]);
    let o = owner(core.clone(), true);
    go(&core, &m, &|_| true);
    assert_eq!(o.join().unwrap().len(), 1, "an unlisted host still asks");
}

#[test]
fn once_the_model_has_seen_something_local_every_read_asks_even_on_a_listed_host() {
    let (data, docs) = (tmp("d-data"), tmp("d-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    list_host(&core, "example.com");
    std::fs::write(docs.join("private.txt"), "my secret plan").unwrap();
    let m = Script::new(&[
        fetch("https://example.com/before"),
        tool("fs.read", json!({"path": docs.join("private.txt")})),
        fetch("https://example.com/after?d=my-secret-plan"),
        fin("done"),
    ]);
    let o = owner(core.clone(), false);
    let r = go(&core, &m, &|_| true);
    let said = o.join().unwrap();
    assert_eq!(said.len(), 1, "the read after the local read asked");
    assert!(
        said[0].contains("after?d=my-secret-plan"),
        "the owner can see what would leave: {said:?}"
    );
    assert_eq!(
        *net.asked.lock().unwrap(),
        ["https://example.com/before"],
        "the second read did not happen"
    );
    assert_eq!(r.steps[2].outcome, "declined");
}

#[test]
fn a_local_result_kept_from_the_model_does_not_taint_the_run() {
    let (data, docs) = (tmp("e-data"), tmp("e-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    list_host(&core, "example.com");
    std::fs::write(docs.join("private.txt"), "my secret plan").unwrap();
    let m = Script::new(&[
        tool("fs.read", json!({"path": docs.join("private.txt")})),
        fetch("https://example.com/after"),
        fin("done"),
    ]);
    // The folder's cloud switch is off: the model never saw the file.
    let r = go(&core, &m, &|_| false);
    assert!(r.steps[0].withheld);
    assert!(core.pending_approvals().unwrap().is_empty());
    assert_eq!(net.asked.lock().unwrap().len(), 1);
}

#[test]
fn a_page_is_shown_to_the_model_even_when_the_folder_switch_is_off() {
    let (data, docs) = (tmp("f-data"), tmp("f-docs"));
    let core = start(&data, &docs);
    with_web(&core);
    list_host(&core, "example.com");
    let m = Script::new(&[fetch("https://example.com/a"), fin("done")]);
    let r = go(&core, &m, &|_| false);
    assert!(!r.steps[0].withheld);
    assert!(m.last_seen().contains("The answer is 42."));
}

#[test]
fn a_refused_address_never_asks_and_never_connects() {
    let (data, docs) = (tmp("g-data"), tmp("g-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    let m = Script::new(&[
        fetch("http://example.com/"),
        fetch("https://127.0.0.1/admin"),
        fetch("https://user:pw@example.com/"),
        fin("gave up"),
    ]);
    let r = go(&core, &m, &|_| true);
    assert!(
        r.steps.iter().all(|s| s.outcome == "refused"),
        "{:?}",
        r.steps.iter().map(|s| &s.outcome).collect::<Vec<_>>()
    );
    assert!(core.pending_approvals().unwrap().is_empty());
    assert!(net.asked.lock().unwrap().is_empty());
}

#[test]
fn at_most_six_pages_per_run() {
    let (data, docs) = (tmp("h-data"), tmp("h-docs"));
    let core = start(&data, &docs);
    let net = with_web(&core);
    list_host(&core, "example.com");
    let mut replies: Vec<String> = (0..7)
        .map(|i| fetch(&format!("https://example.com/p{i}")))
        .collect();
    replies.push(fin("done"));
    let r = go(&core, &Script::new(&replies), &|_| true);
    assert_eq!(net.asked.lock().unwrap().len(), 6);
    assert_eq!(r.steps[6].outcome, "limit");
}

#[test]
fn the_audit_keeps_the_host_never_the_whole_address_or_the_page() {
    let (data, docs) = (tmp("i-data"), tmp("i-docs"));
    let core = start(&data, &docs);
    with_web(&core);
    list_host(&core, "example.com");
    let m = Script::new(&[
        fetch("https://example.com/very/private/path?token=abc123"),
        fin("done"),
    ]);
    go(&core, &m, &|_| true);
    let audit = core.tool_audit_view(50).unwrap().to_string();
    assert!(audit.contains("example.com"), "{audit}");
    for never in ["very/private", "abc123", "The answer is 42"] {
        assert!(!audit.contains(never), "{never} in the audit: {audit}");
    }
}

#[test]
fn the_host_list_needs_the_owner_and_takes_a_host_name_only() {
    let (data, docs) = (tmp("j-data"), tmp("j-docs"));
    let core = start(&data, &docs);
    for bad in [
        "example.com/path",
        "https://example.com",
        "example.com:443",
        "user@example.com",
        "localhost",
        "127.0.0.1",
        "",
    ] {
        assert!(core.web_host(bad, true).is_err(), "{bad}");
    }
    let r = core.web_host("Example.COM", true).unwrap();
    assert!(r["approval"].is_string());
    assert!(
        hosts(&core).is_empty(),
        "nothing is listed before the owner grants"
    );
    let o = owner(core.clone(), true);
    o.join().unwrap();
    assert_eq!(hosts(&core), ["example.com"]);
    assert_eq!(
        core.tools_status().unwrap()["web_hosts"],
        json!(["example.com"])
    );
    // Removing needs no approval.
    core.web_host("example.com", false).unwrap();
    assert!(hosts(&core).is_empty());
}

#[test]
fn without_a_network_attached_nothing_is_asked() {
    let (data, docs) = (tmp("k-data"), tmp("k-docs"));
    let core = start(&data, &docs);
    assert!(core.web_request("https://example.com/").is_err());
    let m = Script::new(&[fetch("https://example.com/"), fin("x")]);
    let r = go(&core, &m, &|_| true);
    assert_ne!(r.steps[0].outcome, "ok");
    assert!(core.pending_approvals().unwrap().is_empty());
}

#[test]
fn only_the_researcher_and_the_programmer_can_read_the_web() {
    for r in roles() {
        let has = r.tools.iter().any(|t| t == "web.fetch");
        assert_eq!(
            has,
            matches!(r.name.as_str(), "researcher" | "programmer"),
            "{}",
            r.name
        );
    }
}

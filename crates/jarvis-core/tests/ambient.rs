//! The ambient assistant's core side (REQ-AMBIENT-ASSISTANT-001): quiet hours hold back what is not
//! critical, bursts are grouped, and work goes on with no interface open. Real core and database; the
//! notifier and the clock are stand-ins.

use jarvis_core::enforce::{EnginePolicy, ExecSpec, SandboxedExecutor};
use jarvis_core::notice_policy::{
    format_time, parse_time, priority, NoticePolicy, Priority, Quiet, SharedClock, GROUP_WINDOW_MS,
};
use jarvis_core::policy::Gate;
use jarvis_core::recovery::{Incident, Notice, Notifier};
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use jarvis_security::policy::{Engine, Grant, Risk, ToolSpec};
use jarvis_security::sandbox::Sandbox;
use jarvis_store::Store;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("jamb-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[derive(Default)]
struct Rec {
    notices: Mutex<Vec<String>>,
    incidents: Mutex<Vec<String>>,
}

impl Notifier for Rec {
    fn channel(&self) -> &str {
        "test"
    }
    fn notify(&self, i: &Incident) -> Result<(), String> {
        self.incidents.lock().unwrap().push(i.kind.clone());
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

struct Time {
    ms: AtomicI64,
    minute: AtomicU16,
}

impl Time {
    fn new(minute: u16) -> Arc<Self> {
        Arc::new(Time {
            ms: AtomicI64::new(1_000_000),
            minute: AtomicU16::new(minute),
        })
    }
    fn clock(self: &Arc<Self>) -> SharedClock {
        let t = self.clone();
        SharedClock(Arc::new(move || {
            (t.ms.load(Ordering::SeqCst), t.minute.load(Ordering::SeqCst))
        }))
    }
}

fn store(tag: &str) -> Arc<Store> {
    Arc::new(Store::open(&tmp(tag).join("jarvis.db")).unwrap())
}

fn notice(kind: &str, text: &str) -> Notice {
    Notice {
        kind: kind.into(),
        text: text.into(),
    }
}

fn event_kinds(s: &Store) -> Vec<String> {
    s.log_after(0, 10_000)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

#[test]
fn times_and_priorities_are_defined_exactly() {
    assert_eq!(parse_time("22:30").unwrap(), 1350);
    assert_eq!(format_time(1350), "22:30");
    for bad in ["24:00", "7:00", "07:60", "0700", "ab:cd", "", "07:00 "] {
        assert!(parse_time(bad).is_err(), "{bad:?}");
    }
    assert_eq!(priority("incident"), Priority::Critical);
    assert_eq!(priority("approval"), Priority::Normal);
    assert_eq!(
        priority("something.new"),
        Priority::Low,
        "an unknown kind is never loud"
    );
    let night = Quiet {
        enabled: true,
        start: 22 * 60,
        end: 7 * 60,
    };
    assert!(
        night.covers(23 * 60)
            && night.covers(0)
            && night.covers(6 * 60 + 59)
            && night.covers(22 * 60)
    );
    assert!(
        !night.covers(7 * 60) && !night.covers(12 * 60) && !night.covers(22 * 60 - 1),
        "end excluded, start included"
    );
    let day = Quiet {
        enabled: true,
        start: 9 * 60,
        end: 17 * 60,
    };
    assert!(
        day.covers(9 * 60)
            && day.covers(16 * 60 + 59)
            && !day.covers(17 * 60)
            && !day.covers(3 * 60)
    );
    assert!(
        !Quiet {
            enabled: false,
            ..night
        }
        .covers(23 * 60),
        "off means off"
    );
    assert!(
        !Quiet {
            enabled: true,
            start: 600,
            end: 600
        }
        .covers(600),
        "equal times are no window"
    );
}

#[test]
fn test_ambient_assistant_001_quiet_hours_hold_back_everything_that_is_not_critical() {
    let st = store("quiet");
    let (rec, time) = (Arc::new(Rec::default()), Time::new(23 * 60));
    let p = NoticePolicy::new(rec.clone(), st.clone(), time.clock().0);
    jarvis_core::notice_policy::set_quiet(&st, Some(true), Some("22:00"), Some("07:00")).unwrap();
    // At 23:00: an approval and a low notice are held back, an incident gets through.
    p.notice(&notice("approval", "Approval needed: tool.delete (R3)"))
        .unwrap();
    p.notice(&notice("task.cancelled", "A task was cancelled"))
        .unwrap();
    p.notify(&Incident {
        id: "i".into(),
        kind: "worker.crash".into(),
        detail: String::new(),
    })
    .unwrap();
    assert_eq!(
        rec.notices.lock().unwrap().len(),
        0,
        "no banner during quiet hours"
    );
    assert_eq!(
        rec.incidents.lock().unwrap().as_slice(),
        ["worker.crash"],
        "an incident is critical"
    );
    // A critical *notice* is delivered too.
    p.notice(&notice("critical", "Disk is failing")).unwrap();
    assert_eq!(
        rec.notices.lock().unwrap().as_slice(),
        ["critical|Disk is failing"]
    );
    // What was held back is recorded, with the kind and the reason and never the text.
    let held: Vec<_> = st
        .log_after(0, 1000)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "notice.held_quiet_hours")
        .map(|e| String::from_utf8_lossy(&e.payload).into_owned())
        .collect();
    assert_eq!(held.len(), 2, "{held:?}");
    assert!(
        held.iter()
            .all(|h| !h.contains("Approval needed") && !h.contains("A task was")),
        "{held:?}"
    );
    // Morning: banners are back.
    time.minute.store(8 * 60, Ordering::SeqCst);
    p.notice(&notice("approval", "Approval needed: tool.cat (R1)"))
        .unwrap();
    assert_eq!(rec.notices.lock().unwrap().len(), 2);
    // Switched off, nothing is held at night.
    time.minute.store(23 * 60, Ordering::SeqCst);
    time.ms.fetch_add(10 * GROUP_WINDOW_MS, Ordering::SeqCst);
    jarvis_core::notice_policy::set_quiet(&st, Some(false), None, None).unwrap();
    p.notice(&notice("approval", "Approval needed: tool.cat (R1)"))
        .unwrap();
    assert_eq!(rec.notices.lock().unwrap().len(), 3);
    // Invalid settings change nothing.
    assert!(jarvis_core::notice_policy::set_quiet(&st, Some(true), Some("25:00"), None).is_err());
    assert!(!jarvis_core::notice_policy::settings(&st).enabled);
}

#[test]
fn a_burst_of_the_same_kind_becomes_one_banner_with_a_count() {
    let st = store("group");
    let (rec, time) = (Arc::new(Rec::default()), Time::new(12 * 60));
    let p = NoticePolicy::new(rec.clone(), st.clone(), time.clock().0);
    for i in 0..5 {
        p.notice(&notice(
            "approval",
            &format!("Approval needed: tool.delete ({i})"),
        ))
        .unwrap();
        time.ms.fetch_add(1_000, Ordering::SeqCst);
    }
    p.notice(&notice("task.cancelled", "A task was cancelled"))
        .unwrap();
    let shown = rec.notices.lock().unwrap().clone();
    assert_eq!(shown.len(), 2, "one banner per kind: {shown:?}");
    assert_eq!(
        event_kinds(&st)
            .iter()
            .filter(|k| *k == "notice.grouped")
            .count(),
        4
    );
    // After the window the next one carries what was held.
    time.ms.fetch_add(GROUP_WINDOW_MS, Ordering::SeqCst);
    p.notice(&notice("approval", "Approval needed: tool.delete (9)"))
        .unwrap();
    let last = rec.notices.lock().unwrap().last().cloned().unwrap();
    assert!(last.ends_with("(+4 similar)"), "{last}");
    // Critical notices are never grouped.
    for _ in 0..3 {
        p.notice(&notice("critical", "Disk is failing")).unwrap();
    }
    assert_eq!(
        rec.notices
            .lock()
            .unwrap()
            .iter()
            .filter(|n| n.starts_with("critical|"))
            .count(),
        3
    );
}

fn call(cl: &mut Client, method: &str, key: &str, payload: &Value) -> (String, String) {
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, key, 10_000);
    r.payload = payload.as_str().map_or_else(
        || payload.to_string().into_bytes(),
        |s| s.as_bytes().to_vec(),
    );
    let resp = cl.call(&r).unwrap();
    (
        resp.status,
        String::from_utf8_lossy(&resp.payload).into_owned(),
    )
}

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn start_with_policy(tag: &str, rec: Arc<Rec>, time: &Arc<Time>) -> (Arc<Core>, PathBuf, PathBuf) {
    let root = tmp(tag);
    let scratch = root.join("scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(scratch.join("victim.txt"), "v").unwrap();
    std::fs::write(scratch.join("other.txt"), "o").unwrap();
    let mut e = Engine::new();
    e.register(ToolSpec {
        name: "tool.delete".into(),
        risk: Risk::R3,
    });
    e.grant(Grant {
        actor: "worker".into(),
        tool: "tool.delete".into(),
        scope: scratch.to_str().unwrap().into(),
        expires_at_ms: i64::MAX,
        required_context: vec![],
    });
    let mut tools = HashMap::new();
    tools.insert(
        "tool.delete".to_string(),
        ExecSpec {
            exe: "/bin/rm".into(),
            fixed_args: vec![],
        },
    );
    let exec = Arc::new(SandboxedExecutor::new(
        Sandbox::system(),
        tools,
        scratch.clone(),
    ));
    let gate = Gate::new(Arc::new(EnginePolicy::new(Arc::new(e))), exec);
    let mut c = CoreConfig::new(
        &root.join("data"),
        Path::new(env!("CARGO_BIN_EXE_jarvis-worker")),
    );
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c.clock = time.clock();
    let core = Core::start_with(c, gate, rec).unwrap();
    (core, root, scratch)
}

#[test]
fn quiet_hours_apply_to_real_approval_requests_and_the_approval_stays_visible() {
    let (rec, time) = (Arc::new(Rec::default()), Time::new(23 * 60));
    let (core, root, scratch) = start_with_policy("wired", rec.clone(), &time);
    let svc = core.serve_ipc(&root.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&root.join("ipc"), "owner").unwrap();
    let (st, _) = call(
        &mut cl,
        "set.notifications",
        "n1",
        &json!({"quiet": {"enabled": true, "start": "22:00", "end": "07:00"}}),
    );
    assert_eq!(st, "OK");
    let id = core
        .submit(
            &format!("200 propose:tool.delete:{}/victim.txt", scratch.display()),
            &jarvis_contracts::new_uuid(),
            30_000,
        )
        .unwrap();
    assert!(wait(10, || core.task_state(&id).unwrap() == "DONE"));
    let snap: Value = serde_json::from_str(&jarvis_core::api::snapshot(&core).unwrap()).unwrap();
    assert_eq!(
        snap["approvals"].as_array().unwrap().len(),
        1,
        "the approval waits and is visible"
    );
    assert!(
        rec.notices.lock().unwrap().is_empty(),
        "but no banner in the night: {:?}",
        rec.notices.lock().unwrap()
    );
    assert!(event_kinds(core.store()).contains(&"notice.held_quiet_hours".to_string()));
    // The next day's request is announced.
    time.minute.store(10 * 60, Ordering::SeqCst);
    let id = core
        .submit(
            &format!("200 propose:tool.delete:{}/other.txt", scratch.display()),
            &jarvis_contracts::new_uuid(),
            30_000,
        )
        .unwrap();
    assert!(wait(10, || core.task_state(&id).unwrap() == "DONE"));
    assert!(wait(5, || rec.notices.lock().unwrap().len() == 1));
    assert!(rec.notices.lock().unwrap()[0].starts_with("approval|Approval needed"));
    // Settings over IPC.
    let (_, b) = call(&mut cl, "get.notifications", "", &json!(""));
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap(),
        json!({"quiet": {"enabled": true, "start": "22:00", "end": "07:00"}})
    );
    assert_eq!(
        call(
            &mut cl,
            "set.notifications",
            "n2",
            &json!({"quiet": {"start": "99:00"}})
        )
        .0,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call(
            &mut cl,
            "set.notifications",
            "n3",
            &json!({"enabled": true})
        )
        .0,
        "INVALID_ARGUMENT"
    );
    let main = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/src/main.rs"),
    )
    .unwrap();
    assert!(!main
        .lines()
        .find(|l| l.starts_with("const ALLOWED"))
        .unwrap()
        .contains("set.notifications"));
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn test_ambient_assistant_001_work_goes_on_when_every_interface_is_closed() {
    let (rec, time) = (Arc::new(Rec::default()), Time::new(12 * 60));
    let (core, root, _) = start_with_policy("closed", rec, &time);
    let svc = core.serve_ipc(&root.join("ipc"), "owner").unwrap();
    // The "interface" starts a task, opens an event stream, then goes away without a goodbye.
    let id = {
        let mut ui = Client::connect(&root.join("ipc"), "owner").unwrap();
        let (st, id) = call(&mut ui, "task.submit", "t1", &json!("1500"));
        assert_eq!(st, "OK");
        let mut stream = Client::connect(&root.join("ipc"), "owner").unwrap();
        let mut r = jarvis_ipc::request("sub", "owner", "events.subscribe", "", 60_000);
        r.payload = b"0".to_vec();
        stream.subscribe(&r).unwrap();
        id
        // both connections are dropped here
    };
    assert!(
        wait(15, || core.task_state(&id).unwrap() == "DONE"),
        "the task finishes with nobody watching: {}",
        core.task_state(&id).unwrap()
    );
    // A new interface sees what happened while none was open.
    let mut ui2 = Client::connect(&root.join("ipc"), "owner").unwrap();
    let (_, snap) = call(&mut ui2, "get.snapshot", "", &json!(""));
    let snap: Value = serde_json::from_str(&snap).unwrap();
    assert!(snap["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == json!(id) && t["state"] == "DONE"));
    svc.stop("owner");
    core.shutdown();
}

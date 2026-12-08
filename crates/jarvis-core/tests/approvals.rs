//! What the owner sees and does when something needs a decision (REQ-UX-003 core side,
//! REQ-RECOVERY-001, REQ-SECURITY-002 through the core): a worker proposes a risky action, the owner is
//! shown exactly that action and answers over IPC, and the core runs it once or not at all. Real
//! policy engine, real sandbox, real IPC.

use jarvis_core::approvals::Ask;
use jarvis_core::enforce::{EnginePolicy, ExecSpec, SandboxedExecutor};
use jarvis_core::notify::{OsNotifier, SCRIPT};
use jarvis_core::policy::Gate;
use jarvis_core::recovery::{Incident, Notice, Notifier};
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use jarvis_security::policy::{Engine, Grant, Risk, ToolSpec};
use jarvis_security::sandbox::Sandbox;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

struct Fx {
    core: Arc<Core>,
    svc: jarvis_core::IpcService,
    ipc: PathBuf,
    scratch: PathBuf,
    outside: PathBuf,
    exec: Arc<SandboxedExecutor>,
    rec: Arc<Rec>,
}

fn fx(tag: &str, active: usize) -> Fx {
    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("japr-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (scratch, outside) = (root.join("scratch"), root.join("outside"));
    for d in [&scratch, &outside] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(scratch.join("victim.txt"), "v").unwrap();
    std::fs::write(scratch.join("other.txt"), "o").unwrap();
    std::fs::write(outside.join("far.txt"), "f").unwrap();
    let mut e = Engine::new();
    for (n, r) in [
        ("tool.cat", Risk::R1),
        ("tool.delete", Risk::R3),
        ("tool.wipe", Risk::R4),
    ] {
        e.register(ToolSpec {
            name: n.into(),
            risk: r,
        });
        e.grant(Grant {
            actor: "worker".into(),
            tool: n.into(),
            scope: scratch.to_str().unwrap().into(),
            expires_at_ms: i64::MAX,
            required_context: vec![],
        });
    }
    let mut tools = HashMap::new();
    for (n, exe) in [
        ("tool.cat", "/bin/cat"),
        ("tool.delete", "/bin/rm"),
        ("tool.wipe", "/bin/rm"),
    ] {
        tools.insert(n.to_string(), ExecSpec::new(exe.into(), vec![]));
    }
    let exec = Arc::new(SandboxedExecutor::new(
        Sandbox::system(),
        tools,
        scratch.clone(),
    ));
    let gate = Gate::new(Arc::new(EnginePolicy::new(Arc::new(e))), exec.clone());
    let mut c = CoreConfig::new(
        &root.join("data"),
        &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")),
    );
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c.max_active = active;
    let rec = Arc::new(Rec::default());
    let core = Core::start_with(c, gate, rec.clone()).unwrap();
    let ipc = root.join("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    Fx {
        core,
        svc,
        ipc,
        scratch,
        outside,
        exec,
        rec,
    }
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

fn ipc(f: &Fx, method: &str, text: &str) -> (String, String) {
    let mut cl = Client::connect(&f.ipc, "owner").unwrap();
    let key = if method.starts_with("get") {
        String::new()
    } else {
        jarvis_contracts::new_uuid()
    };
    let mut r = jarvis_ipc::request("x", "owner", method, &key, 10_000);
    r.payload = text.as_bytes().to_vec();
    let resp = cl.call(&r).unwrap();
    (
        resp.status,
        String::from_utf8_lossy(&resp.payload).into_owned(),
    )
}

fn pending(f: &Fx) -> Vec<Value> {
    let (st, body) = ipc(f, "get.approvals", "");
    assert_eq!(st, "OK");
    serde_json::from_str::<Value>(&body)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

fn propose_delete(f: &Fx, file: &str) -> String {
    let id = f
        .core
        .submit(
            &format!("0 propose:tool.delete:{}/{file}", f.scratch.display()),
            &jarvis_contracts::new_uuid(),
            30_000,
        )
        .unwrap();
    assert!(wait(10, || f.core.task_state(&id).unwrap() == "DONE"));
    // The state is DONE a moment before the result is readable: wait for it, then assert on it.
    assert!(wait(10, || f.core.done_result(&id).is_some()));
    id
}

fn finish(f: Fx) {
    f.svc.stop("owner");
    f.core.shutdown();
}

#[test]
fn test_ux_003_a_proposal_that_needs_approval_waits_and_shows_exactly_what_would_run() {
    let f = fx("show", 2);
    let task = propose_delete(&f, "victim.txt");
    assert_eq!(
        f.core.done_result(&task).as_deref(),
        Some("proposed:NEEDS_APPROVAL")
    );
    assert!(f.scratch.join("victim.txt").exists(), "nothing ran");
    assert!(f.exec.outputs().is_empty());
    let list = pending(&f);
    assert_eq!(list.len(), 1);
    let a = &list[0];
    let target = format!("{}/victim.txt", f.scratch.display());
    assert_eq!(
        (a["tool"].as_str(), a["target"].as_str(), a["risk"].as_str()),
        (Some("tool.delete"), Some(target.as_str()), Some("R3"))
    );
    assert_eq!(a["task_id"], task.as_str());
    assert_eq!(a["actor"], "worker");
    assert_eq!(a["action_hash"].as_str().unwrap().len(), 64);
    assert!(a["summary"].as_str().unwrap().contains("tool.delete"));
    let ttl = a["expires_at"].as_i64().unwrap() - a["created_at"].as_i64().unwrap();
    assert_eq!(ttl, 15 * 60_000, "the owner is told when it expires");
    // The same thing is in the snapshot, and the owner was notified once.
    let (_, snap) = ipc(&f, "get.snapshot", "");
    let snap: Value = serde_json::from_str(&snap).unwrap();
    assert_eq!(snap["approvals"][0]["id"], a["id"]);
    assert_eq!(snap["approvals"][0]["target"], a["target"]);
    assert_eq!(
        f.rec.notices.lock().unwrap().as_slice(),
        ["approval|Approval needed: tool.delete (R3)"]
    );
    // The same proposal again does not pile up a second request or another notification.
    propose_delete(&f, "victim.txt");
    assert_eq!(pending(&f).len(), 1);
    assert_eq!(f.rec.notices.lock().unwrap().len(), 1);
    // A different target is a different request.
    propose_delete(&f, "other.txt");
    assert_eq!(pending(&f).len(), 2);
    finish(f);
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn concurrent_proposals_receive_their_own_worker_replies() {
    let f = fx("reply-correlation", 2);
    let allowed = f
        .core
        .submit(
            &format!("0 propose:tool.cat:{}/victim.txt", f.scratch.display()),
            "allowed",
            30_000,
        )
        .unwrap();
    let approval = f
        .core
        .submit(
            &format!("0 propose:tool.delete:{}/other.txt", f.scratch.display()),
            "approval",
            30_000,
        )
        .unwrap();
    assert!(wait(10, || {
        f.core.task_state(&allowed).unwrap() == "DONE"
            && f.core.task_state(&approval).unwrap() == "DONE"
            && f.core.done_result(&allowed).is_some()
            && f.core.done_result(&approval).is_some()
    }));
    assert_eq!(
        f.core.done_result(&allowed).as_deref(),
        Some("proposed:ALLOWED")
    );
    assert_eq!(
        f.core.done_result(&approval).as_deref(),
        Some("proposed:NEEDS_APPROVAL")
    );
    assert!(f.scratch.join("other.txt").exists());
    let approvals = pending(&f);
    assert_eq!(approvals.len(), 1);
    assert_eq!(approvals[0]["task_id"], approval.as_str());
    finish(f);
}

// Needs the macOS sandbox, Swift helpers or Unix tools (/bin/cat, /bin/rm, pgrep): on Windows the
// sandbox is refused by design (ADR-031), so this runs on macOS only, where it still gates.
#[cfg(not(windows))]
#[test]
fn granting_runs_exactly_that_action_once_and_a_second_grant_is_refused() {
    let f = fx("grant", 2);
    let task = propose_delete(&f, "victim.txt");
    let id = pending(&f)[0]["id"].as_str().unwrap().to_string();
    let (st, out) = ipc(&f, "approval.decide", &format!("grant {id}"));
    assert_eq!(
        (st.as_str(), out.as_str()),
        ("OK", "Executed { output_len: 0 }")
    );
    assert!(
        !f.scratch.join("victim.txt").exists(),
        "the approved deletion ran"
    );
    assert!(f.scratch.join("other.txt").exists(), "and nothing else");
    assert!(pending(&f).is_empty());
    for verb in ["grant", "deny"] {
        let (st, _) = ipc(&f, "approval.decide", &format!("{verb} {id}"));
        assert_eq!(
            st, "PERMISSION_DENIED",
            "a decided approval cannot be used again ({verb})"
        );
    }
    let kinds: Vec<String> = f
        .core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.aggregate_id == id)
        .map(|e| e.kind)
        .collect();
    for k in [
        "approval.requested",
        "approval.consumed",
        "approval.executed",
    ] {
        assert!(kinds.contains(&k.to_string()), "{k} in {kinds:?}");
    }
    // The task's effect is on record, so a retry of the same proposal would be told it already happened.
    let status: String = f
        .core
        .store()
        .read(|c| {
            c.query_row(
                "SELECT status FROM effect_log WHERE task_id=?1",
                [&task],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert_eq!(status, "DONE");
    finish(f);
}

#[test]
fn denying_runs_nothing_and_cannot_be_undone() {
    let f = fx("deny", 2);
    propose_delete(&f, "victim.txt");
    let id = pending(&f)[0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        ipc(&f, "approval.decide", &format!("deny {id}")),
        ("OK".into(), "Denied".into())
    );
    assert!(f.scratch.join("victim.txt").exists());
    assert_eq!(
        ipc(&f, "approval.decide", &format!("grant {id}")).0,
        "PERMISSION_DENIED"
    );
    assert!(f.scratch.join("victim.txt").exists());
    assert!(f.exec.outputs().is_empty());
    finish(f);
}

#[test]
fn an_expired_or_tampered_approval_cannot_be_used() {
    let f = fx("bad", 2);
    propose_delete(&f, "victim.txt");
    propose_delete(&f, "other.txt");
    let list = pending(&f);
    let (a, b) = (
        list[0]["id"].as_str().unwrap().to_string(),
        list[1]["id"].as_str().unwrap().to_string(),
    );
    // Expired: refused and nothing runs.
    f.core
        .store()
        .write(|tx| tx.execute("UPDATE approvals SET expires_at = 1 WHERE id=?1", [&a]))
        .unwrap();
    assert_eq!(
        ipc(&f, "approval.decide", &format!("grant {a}")).0,
        "PERMISSION_DENIED"
    );
    assert!(f.scratch.join("victim.txt").exists());
    // Someone edits the stored target to another file the policy would allow: only the hash that was
    // shown to the owner notices.
    std::fs::write(f.scratch.join("third.txt"), "t").unwrap();
    let third = format!("{}/third.txt", f.scratch.display());
    f.core
        .store()
        .write(|tx| tx.execute("UPDATE approvals SET target=?2 WHERE id=?1", (&b, &third)))
        .unwrap();
    assert_eq!(
        ipc(&f, "approval.decide", &format!("grant {b}")).0,
        "PERMISSION_DENIED"
    );
    assert!(f.scratch.join("third.txt").exists() && f.scratch.join("other.txt").exists());
    assert!(f.exec.outputs().is_empty());
    finish(f);
}

#[test]
fn the_owner_cannot_smuggle_another_action_through_the_decision() {
    let f = fx("smuggle", 2);
    propose_delete(&f, "victim.txt");
    let id = pending(&f)[0]["id"].as_str().unwrap().to_string();
    for text in [
        format!("grant {id} tool.delete {}/other.txt", f.scratch.display()),
        format!("grant {id}; grant {id}"),
        "grant".to_string(),
        format!("approve {id}"),
        String::new(),
        format!("grant {}", "x".repeat(10_000)),
    ] {
        let (st, _) = ipc(&f, "approval.decide", &text);
        assert!(
            st == "INVALID_ARGUMENT" || st == "PERMISSION_DENIED",
            "{text:?} -> {st}"
        );
    }
    assert!(f.scratch.join("victim.txt").exists() && f.scratch.join("other.txt").exists());
    assert_eq!(pending(&f).len(), 1, "still waiting");
    finish(f);
}

#[test]
fn an_approval_never_widens_what_the_policy_allows() {
    let f = fx("policy", 2);
    // Out of scope: the policy says deny (not "needs approval"), so nothing is even asked.
    let far = format!("{}/far.txt", f.outside.display());
    let t = f
        .core
        .submit(&format!("200 propose:tool.delete:{far}"), "far", 30_000)
        .unwrap();
    assert!(wait(10, || f.core.task_state(&t).unwrap() == "DONE"));
    assert_eq!(f.core.done_result(&t).as_deref(), Some("proposed:DENIED"));
    assert!(pending(&f).is_empty());
    // Critical risk is never approvable.
    let t = f
        .core
        .submit(
            &format!("200 propose:tool.wipe:{}/other.txt", f.scratch.display()),
            "wipe",
            30_000,
        )
        .unwrap();
    assert!(wait(10, || f.core.task_state(&t).unwrap() == "DONE"));
    assert_eq!(f.core.done_result(&t).as_deref(), Some("proposed:DENIED"));
    assert!(pending(&f).is_empty());
    // Asking the owner directly for an action the policy forbids: the approval cannot be spent on it.
    let id = f
        .core
        .request_approval(&Ask {
            actor: "worker",
            tool: "tool.delete",
            target: &far,
            risk: "R3",
            summary: "delete a far file",
            task_id: None,
        })
        .unwrap();
    assert_eq!(
        ipc(&f, "approval.decide", &format!("grant {id}")).0,
        "PERMISSION_DENIED"
    );
    assert!(f.outside.join("far.txt").exists());
    let still: Vec<Value> = pending(&f);
    assert_eq!(
        still.len(),
        1,
        "a refused action does not use up the approval"
    );
    // Secrets are never put in front of the owner or stored.
    let secret = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    assert!(f
        .core
        .request_approval(&Ask {
            actor: "worker",
            tool: "tool.delete",
            target: &secret,
            risk: "R3",
            summary: "x",
            task_id: None
        })
        .is_err());
    finish(f);
}

#[test]
fn the_owner_can_cancel_queued_and_running_tasks_and_pending_approvals_go_with_them() {
    let f = fx("cancel", 1);
    let running = f.core.submit("5000", "long", 60_000).unwrap();
    assert!(wait(5, || f.core.task_state(&running).unwrap() == "RUNNING"));
    let queued = f.core.submit("5000", "queued", 60_000).unwrap();
    // Queued: never starts.
    assert_eq!(
        ipc(&f, "task.cancel", &queued),
        ("OK".into(), "CANCELLED".into())
    );
    // Running: asked to stop, then stopped.
    assert_eq!(
        ipc(&f, "task.cancel", &running),
        ("OK".into(), "CANCEL_REQUESTED".into())
    );
    assert!(wait(5, || f.core.task_state(&running).unwrap() == "CANCELLED"));
    std::thread::sleep(Duration::from_millis(300));
    for id in [&running, &queued] {
        assert_eq!(f.core.task_state(id).unwrap(), "CANCELLED");
        assert_eq!(
            f.core.done_events(id),
            0,
            "a cancelled task does not later report success"
        );
    }
    let kinds: Vec<String> = f
        .core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.aggregate_id == running)
        .map(|e| e.kind)
        .collect();
    assert!(
        kinds.contains(&"task.cancel_requested".to_string())
            && kinds.contains(&"task.cancelled".to_string()),
        "{kinds:?}"
    );
    // Finished and unknown tasks cannot be cancelled.
    let done = f.core.submit("10", "quick", 60_000).unwrap();
    assert!(wait(10, || f.core.task_state(&done).unwrap() == "DONE"));
    assert_eq!(ipc(&f, "task.cancel", &done).0, "INVALID_ARGUMENT");
    assert_eq!(ipc(&f, "task.cancel", "no-such-task").0, "INVALID_ARGUMENT");
    // The worker is fine afterwards.
    let again = f.core.submit("10", "after", 60_000).unwrap();
    assert!(wait(10, || f.core.task_state(&again).unwrap() == "DONE"));
    finish(f);

    // Cancelling a task withdraws the approvals that were waiting on it.
    let f = fx("cancel2", 1);
    let t = f
        .core
        .submit(
            &format!(
                "4000 propose:tool.delete:{}/victim.txt",
                f.scratch.display()
            ),
            "t",
            60_000,
        )
        .unwrap();
    assert!(wait(10, || !pending(&f).is_empty()));
    assert_eq!(ipc(&f, "task.cancel", &t).0, "OK");
    assert!(pending(&f).is_empty());
    finish(f);
}

// ---- notifications ------------------------------------------------------------------------

fn capture() -> (OsNotifier, Arc<Mutex<Vec<Vec<String>>>>) {
    let seen: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let s2 = seen.clone();
    (
        OsNotifier::with_runner(Arc::new(move |args: &[String]| {
            s2.lock().unwrap().push(args.to_vec());
            true
        })),
        seen,
    )
}

#[test]
fn test_recovery_001_notifications_cannot_inject_script_and_never_carry_incident_details() {
    let (n, seen) = capture();
    let evil = "x\" & (do shell script \"touch /tmp/pwned\") & \"\n\u{7}";
    n.notice(&Notice {
        kind: "approval".into(),
        text: format!("Approval needed: {evil} (R3)"),
    })
    .unwrap();
    n.notify(&Incident {
        id: "i".into(),
        kind: format!("worker.crash{evil}"),
        detail: "/Users/me/secret-project/notes.txt".into(),
    })
    .unwrap();
    let calls = seen.lock().unwrap();
    assert_eq!(calls.len(), 2);
    for c in calls.iter() {
        assert_eq!(c[0], "-e");
        assert_eq!(
            c[1],
            SCRIPT.replace("\\n", "\n"),
            "the script is a constant: user text never becomes code"
        );
        assert_eq!(c[2], "--");
        assert!(
            c[3].chars().all(|ch| !ch.is_control()) && c[3].chars().count() <= 140,
            "{:?}",
            c[3]
        );
        assert_eq!(c[4], "JARVIS");
        assert!(
            !c[3].contains("secret-project"),
            "incident details are not shown"
        );
    }
    assert!(
        calls[0][3].contains("do shell script"),
        "the text is shown as text"
    );
    drop(calls);
    // A burst is cut off after five, and a refused notice is an error, not a crash.
    let (n, seen) = capture();
    let results: Vec<bool> = (0..8)
        .map(|i| {
            n.notice(&Notice {
                kind: "approval".into(),
                text: format!("n{i}"),
            })
            .is_ok()
        })
        .collect();
    assert_eq!(results, [true, true, true, true, true, false, false, false]);
    assert_eq!(seen.lock().unwrap().len(), 5);
    // A failing runner is reported.
    let n = OsNotifier::with_runner(Arc::new(|_: &[String]| false));
    assert!(n
        .notice(&Notice {
            kind: "approval".into(),
            text: "x".into()
        })
        .is_err());
}

#[test]
fn an_incident_reaches_the_owner_through_the_notifier_and_is_listed_in_the_snapshot() {
    let f = fx("incident", 2);
    f.core.submit("20 garbage", "g", 30_000).unwrap();
    assert!(wait(15, || !f.rec.incidents.lock().unwrap().is_empty()));
    assert!(f
        .rec
        .incidents
        .lock()
        .unwrap()
        .iter()
        .any(|k| k == "worker.protocol_violations"));
    let (_, snap) = ipc(&f, "get.snapshot", "");
    let snap: Value = serde_json::from_str(&snap).unwrap();
    assert!(snap["incidents"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["kind"] == "worker.protocol_violations"));
    let _ = Path::new("/");
    finish(f);
}

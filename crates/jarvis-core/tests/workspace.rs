//! The workspace and task control (REQ-UX-002, REQ-UX-003 core side): projects that resume after a
//! restart, content that is validated and stored encrypted, progress and intermediate results, and
//! pausing, resuming and cancelling work. Real core, real database, real workers.

use jarvis_core::policy::Gate;
use jarvis_core::workspace::{b64_decode, b64_encode};
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use jarvis_privacy::at_rest::ObjectKeys;
use jarvis_privacy::keystore::MemoryKeyStore;
use jarvis_store::rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jwsp-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg(data: &Path, worker: &Path) -> CoreConfig {
    let mut c = CoreConfig::new(data, worker);
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c.max_active = 2;
    c
}

fn start(data: &Path) -> Arc<Core> {
    Core::start(
        cfg(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker"))),
        Gate::default(),
    )
    .unwrap()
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

fn state(core: &Core, id: &str) -> String {
    core.task_state(id).unwrap()
}

// A valid 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xff, 0xff, 0x3f,
    0x00, 0x05, 0xfe, 0x02, 0xfe, 0xa7, 0x35, 0x81, 0x84, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e,
    0x44, 0xae, 0x42, 0x60, 0x82,
];

#[test]
fn base64_round_trips_and_refuses_garbage() {
    for n in 0..40 {
        let v: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
        assert_eq!(b64_decode(&b64_encode(&v)).unwrap(), v, "{n}");
    }
    assert_eq!(b64_encode(b"Man"), "TWFu");
    assert_eq!(b64_encode(b"Ma"), "TWE=");
    assert_eq!(b64_decode("TWE=").unwrap(), b"Ma");
    assert!(b64_decode("T*Fu").is_none());
    assert!(b64_decode("T").is_none());
}

#[test]
fn test_ux_002_a_project_resumes_after_a_restart_with_everything_in_it() {
    let data = tmp("resume").join("d");
    let (project, art_txt, art_png, task, before);
    {
        let core = start(&data);
        project = core.create_project("Quarterly review").unwrap();
        let m1 = core
            .add_message(&project, None, "user", "text", "What changed in Q3?")
            .unwrap();
        let conv = m1["conversation"].as_str().unwrap().to_string();
        core.add_message(
            &project,
            Some(&conv),
            "assistant",
            "markdown",
            "# Q3\n\n- revenue **up**\n- costs flat",
        )
        .unwrap();
        core.add_message(&project, Some(&conv), "assistant", "table", "a,b\n1,2")
            .unwrap();
        core.add_message(
            &project,
            Some(&conv),
            "assistant",
            "html",
            "<script>alert(1)</script><b>bold</b>",
        )
        .unwrap();
        art_txt = core
            .add_artifact(
                &project,
                "notes.md",
                "text/markdown",
                "# Notes\nline".as_bytes(),
            )
            .unwrap();
        art_png = core
            .add_artifact(&project, "dot.png", "image/png", PNG)
            .unwrap();
        task = core.submit("400 progress", "wk", 30_000).unwrap();
        core.link_task(&project, &task, "Summarize Q3").unwrap();
        assert!(wait(10, || state(&core, &task) == "DONE"));
        before = core.project_view(&project).unwrap();
        core.shutdown();
    }
    let core = start(&data);
    let after = core.project_view(&project).unwrap();
    assert_eq!(before, after, "the project looks exactly as it did");
    let msgs = after["conversations"][0]["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 4);
    assert_eq!(msgs[1]["body"], "# Q3\n\n- revenue **up**\n- costs flat");
    assert_eq!(
        (msgs[3]["format"].as_str(), msgs[3]["role"].as_str()),
        (Some("html"), Some("assistant"))
    );
    assert_eq!(after["conversations"][0]["title"], "Conversation 1");
    assert_eq!(after["artifacts"].as_array().unwrap().len(), 2);
    let t = &after["tasks"][0];
    assert_eq!(
        (
            t["title"].as_str(),
            t["state"].as_str(),
            t["percent"].as_i64()
        ),
        (Some("Summarize Q3"), Some("DONE"), Some(100))
    );
    let steps: Vec<i64> = t["progress"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["percent"].as_i64().unwrap())
        .collect();
    assert_eq!(steps, [25, 50, 75, 100], "intermediate progress was kept");
    assert_eq!(
        core.artifact_content(&art_txt).unwrap()["text"],
        "# Notes\nline"
    );
    let png = core.artifact_content(&art_png).unwrap();
    assert_eq!(b64_decode(png["b64"].as_str().unwrap()).unwrap(), PNG);
    let list = core.list_projects().unwrap();
    assert_eq!(
        (
            list[0]["name"].as_str(),
            list[0]["tasks"].as_i64(),
            list[0]["artifacts"].as_i64()
        ),
        (Some("Quarterly review"), Some(1), Some(2))
    );
    core.shutdown();
}

#[test]
fn content_is_validated_before_it_is_stored() {
    let core = start(&tmp("valid").join("d"));
    let p = core.create_project("p").unwrap();
    let other = core.create_project("other").unwrap();
    core.add_message(&other, None, "user", "text", "hello")
        .unwrap();
    for (what, r) in [
        ("empty name", core.create_project("")),
        ("long name", core.create_project(&"n".repeat(121))),
        ("control char", core.create_project("a\nb")),
    ] {
        assert!(r.is_err(), "{what}");
    }
    let secret = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    assert!(core.create_project(&secret).is_err());
    let objects_before: i64 = core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM objects", [], |r| r.get(0)))
        .unwrap();
    for (what, r) in [
        (
            "unknown project",
            core.add_message("nope", None, "user", "text", "x"),
        ),
        ("bad role", core.add_message(&p, None, "root", "text", "x")),
        (
            "bad format",
            core.add_message(&p, None, "user", "script", "x"),
        ),
        ("empty", core.add_message(&p, None, "user", "text", "")),
        (
            "too long",
            core.add_message(&p, None, "user", "text", &"x".repeat(64 * 1024 + 1)),
        ),
        (
            "secret",
            core.add_message(&p, None, "user", "text", &format!("my key is {secret}")),
        ),
        (
            "unknown conversation",
            core.add_message(&p, Some("nope"), "user", "text", "x"),
        ),
    ] {
        assert!(r.is_err(), "{what}");
    }
    // A conversation of another project cannot be written to, and no stray content is left behind.
    let other_conv = core.project_view(&other).unwrap()["conversations"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(core
        .add_message(&p, Some(&other_conv), "user", "text", "sneaky")
        .is_err());
    let objects_after: i64 = core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM objects", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(
        objects_before, objects_after,
        "refused messages leave no content behind"
    );
    for (what, name, media, bytes) in [
        (
            "svg",
            "a.svg",
            "image/svg+xml",
            b"<svg onload=alert(1)/>".to_vec(),
        ),
        (
            "javascript",
            "a.js",
            "application/javascript",
            b"alert(1)".to_vec(),
        ),
        (
            "png that is text",
            "a.png",
            "image/png",
            b"not a png".to_vec(),
        ),
        ("jpeg that is a png", "a.jpg", "image/jpeg", PNG.to_vec()),
        (
            "text that is binary",
            "a.txt",
            "text/plain",
            vec![0xff, 0xfe, 0x00, 0x80],
        ),
        (
            "too large",
            "big.txt",
            "text/plain",
            vec![b'a'; (1 << 20) + 1],
        ),
        ("empty", "e.txt", "text/plain", vec![]),
        (
            "secret",
            "k.txt",
            "text/plain",
            format!("key {secret}").into_bytes(),
        ),
        ("bad name", "", "text/plain", b"x".to_vec()),
    ] {
        assert!(
            core.add_artifact(&p, name, media, &bytes).is_err(),
            "{what}"
        );
    }
    assert!(core
        .add_artifact("nope", "a.txt", "text/plain", b"x")
        .is_err());
    assert!(core.add_artifact(&p, "ok.png", "image/png", PNG).is_ok());
    assert!(core.artifact_content("nope").is_err());
    assert!(core.link_task(&p, "no-such-task", "t").is_err());
    assert!(core.link_task("nope", "x", "t").is_err());
    assert!(core.project_view("nope").is_err());
    core.shutdown();
}

#[test]
fn stored_content_is_encrypted_at_rest_and_still_readable() {
    let dir = tmp("enc");
    let core = start(&dir.join("d"));
    core.store().set_cipher(Arc::new(
        ObjectKeys::open(Arc::new(MemoryKeyStore::default())).unwrap(),
    ));
    let p = core.create_project("secret plans").unwrap();
    core.add_message(&p, None, "user", "text", "the zephyr-quartz-ledger plan")
        .unwrap();
    core.add_artifact(&p, "n.txt", "text/plain", b"quartz-ledger-attachment")
        .unwrap();
    let v = core.project_view(&p).unwrap();
    assert_eq!(
        v["conversations"][0]["messages"][0]["body"],
        "the zephyr-quartz-ledger plan"
    );
    core.store().scrub().unwrap();
    let mut raw = std::fs::read(dir.join("d/jarvis.db")).unwrap();
    raw.extend(std::fs::read(dir.join("d/jarvis.db-wal")).unwrap_or_default());
    let has = |n: &str| {
        raw.windows(n.len())
            .any(|w| w.eq_ignore_ascii_case(n.as_bytes()))
    };
    assert!(
        !has("zephyr-quartz") && !has("quartz-ledger-attachment"),
        "message and artifact content are not in the database file"
    );
    core.shutdown();
}

fn call(cl: &mut Client, method: &str, key: &str, payload: &Value) -> (String, String) {
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, key, 10_000);
    r.payload = if let Some(s) = payload.as_str() {
        s.as_bytes().to_vec()
    } else {
        payload.to_string().into_bytes()
    };
    let resp = cl.call(&r).unwrap();
    (
        resp.status,
        String::from_utf8_lossy(&resp.payload).into_owned(),
    )
}

#[test]
fn the_workspace_is_available_over_ipc_with_the_same_guarantees() {
    let dir = tmp("ipc");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let (st, id) = call(
        &mut cl,
        "workspace.project.create",
        "k1",
        &json!({"name": "Via IPC"}),
    );
    assert_eq!(st, "OK");
    assert_eq!(
        call(
            &mut cl,
            "workspace.project.create",
            "k1",
            &json!({"name": "Via IPC"})
        ),
        ("OK".into(), id.clone()),
        "a repeat is answered, not run"
    );
    assert_eq!(
        call(
            &mut cl,
            "workspace.project.create",
            "k1",
            &json!({"name": "Different"})
        )
        .0,
        "INVALID_ARGUMENT"
    );
    let (_, list) = call(&mut cl, "get.projects", "", &json!(""));
    assert_eq!(
        serde_json::from_str::<Value>(&list)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let (st, m) = call(
        &mut cl,
        "workspace.message.add",
        "k2",
        &json!({"project": id, "role": "user", "format": "markdown", "body": "**hi**"}),
    );
    assert_eq!(st, "OK", "{m}");
    let (st, aid) = call(
        &mut cl,
        "workspace.artifact.add",
        "k3",
        &json!({"project": id, "name": "dot.png", "media_type": "image/png", "content_b64": b64_encode(PNG)}),
    );
    assert_eq!(st, "OK", "{aid}");
    let (_, art) = call(&mut cl, "get.artifact", "", &json!(aid));
    let art: Value = serde_json::from_str(&art).unwrap();
    assert_eq!(b64_decode(art["b64"].as_str().unwrap()).unwrap(), PNG);
    let (_, view) = call(&mut cl, "get.project", "", &json!(id));
    assert_eq!(
        serde_json::from_str::<Value>(&view).unwrap()["conversations"][0]["messages"][0]["body"],
        "**hi**"
    );
    for (what, method, key, p) in [
        ("not json", "workspace.message.add", "e1", json!("{nope")),
        (
            "missing field",
            "workspace.message.add",
            "e2",
            json!({"project": id}),
        ),
        (
            "bad base64",
            "workspace.artifact.add",
            "e3",
            json!({"project": id, "name": "x", "media_type": "image/png", "content_b64": "!!!"}),
        ),
        ("unknown project", "get.project", "", json!("nope")),
    ] {
        assert_eq!(
            call(&mut cl, method, key, &p).0,
            "INVALID_ARGUMENT",
            "{what}"
        );
    }
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn a_running_task_reports_progress_that_the_owner_can_see_while_it_runs() {
    let core = start(&tmp("progress").join("d"));
    let p = core.create_project("p").unwrap();
    let t = core.submit("800 progress", "t", 30_000).unwrap();
    core.link_task(&p, &t, "Long job").unwrap();
    assert!(wait(10, || core.project_view(&p).unwrap()["tasks"][0]
        ["percent"]
        .as_i64()
        .unwrap_or(0)
        >= 50));
    let mid = core.project_view(&p).unwrap();
    assert_eq!(
        mid["tasks"][0]["state"], "RUNNING",
        "visible before it is finished"
    );
    assert!(mid["tasks"][0]["progress"][0]["note"]
        .as_str()
        .unwrap()
        .contains("step"));
    assert!(wait(10, || state(&core, &t) == "DONE"));
    let events: Vec<String> = core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.aggregate_id == t)
        .map(|e| e.kind)
        .collect();
    assert_eq!(events.iter().filter(|k| *k == "task.progress").count(), 4);
    core.shutdown();
}

#[test]
fn test_ux_003_tasks_can_be_paused_resumed_and_cancelled() {
    let dir = tmp("pause");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let t = core.submit("2000 progress", "p", 60_000).unwrap();
    assert!(wait(5, || state(&core, &t) == "RUNNING"));
    assert!(
        call(&mut cl, "task.resume", "r0", &json!(t)).0 == "INVALID_ARGUMENT",
        "only a paused task can be resumed"
    );
    assert_eq!(
        call(&mut cl, "task.pause", "k1", &json!(t)),
        ("OK".into(), "PAUSE_REQUESTED".into())
    );
    assert!(
        wait(5, || state(&core, &t) == "PAUSED"),
        "{}",
        state(&core, &t)
    );
    let rows = |core: &Core| -> i64 {
        core.store()
            .read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM task_progress WHERE task_id=?1",
                    [&t],
                    |r| r.get(0),
                )
            })
            .unwrap()
    };
    let held = rows(&core);
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(
        (rows(&core), state(&core, &t).as_str()),
        (held, "PAUSED"),
        "nothing advances while paused"
    );
    assert_eq!(
        call(&mut cl, "task.pause", "k2", &json!(t)).0,
        "INVALID_ARGUMENT",
        "already paused"
    );
    assert_eq!(call(&mut cl, "task.resume", "k3", &json!(t)).0, "OK");
    assert!(
        wait(40, || state(&core, &t) == "DONE"),
        "{}",
        state(&core, &t)
    );
    assert!(rows(&core) > held, "it carried on from where it was");
    let kinds: Vec<String> = core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|e| e.aggregate_id == t)
        .map(|e| e.kind)
        .collect();
    for k in [
        "task.pause_requested",
        "task.pause_sent",
        "task.paused",
        "task.resume_requested",
        "task.resumed",
        "task.done",
    ] {
        assert!(kinds.contains(&k.to_string()), "{k} in {kinds:?}");
    }
    // A paused task can be cancelled.
    let t2 = core.submit("5000", "p2", 60_000).unwrap();
    assert!(wait(5, || state(&core, &t2) == "RUNNING"));
    assert_eq!(call(&mut cl, "task.pause", "k4", &json!(t2)).0, "OK");
    assert!(wait(5, || state(&core, &t2) == "PAUSED"));
    assert_eq!(
        call(&mut cl, "task.cancel", "k5", &json!(t2)),
        ("OK".into(), "CANCEL_REQUESTED".into())
    );
    assert!(wait(5, || state(&core, &t2) == "CANCELLED"));
    assert_eq!(core.done_events(&t2), 0);
    // Queued, finished and unknown tasks cannot be paused.
    assert_eq!(
        call(&mut cl, "task.pause", "k6", &json!(t)).0,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call(&mut cl, "task.pause", "k7", &json!("nope")).0,
        "INVALID_ARGUMENT"
    );
    svc.stop("owner");
    core.shutdown();
}

#[cfg(unix)]
#[test]
fn a_worker_that_cannot_pause_does_not_leave_the_task_stuck() {
    let dir = tmp("nopause");
    let script = dir.join("w.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\necho 'READY envleaks=0'\nwhile read -r line; do\n  case \"$line\" in\n    PING) echo PONG;;\n    TASK*) id=$(echo \"$line\" | cut -d' ' -f2); ( sleep 9; echo \"DONE $id ok\" ) &;;\n    EXIT) exit 0;;\n  esac\ndone\n",
    )
    .unwrap();
    let mut perms =
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&script).unwrap().permissions());
    perms |= 0o700;
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(perms)).unwrap();
    let core = Core::start(cfg(&dir.join("d"), &script), Gate::default()).unwrap();
    let t = core.submit("1", "t", 60_000).unwrap();
    assert!(wait(5, || state(&core, &t) == "RUNNING"));
    core.pause_task(&t).unwrap();
    assert!(wait(3, || state(&core, &t) == "PAUSING"));
    assert!(
        wait(10, || state(&core, &t) == "RUNNING"),
        "after five seconds without an answer it is running again: {}",
        state(&core, &t)
    );
    let kinds: Vec<String> = core
        .store()
        .log_after(0, 1000)
        .unwrap()
        .into_iter()
        .filter(|e| e.aggregate_id == t)
        .map(|e| e.kind)
        .collect();
    assert!(
        kinds.contains(&"task.pause_unsupported".to_string()),
        "{kinds:?}"
    );
    assert!(wait(15, || state(&core, &t) == "DONE"));
    core.shutdown();
}

#[test]
fn paused_and_cancelling_tasks_are_handled_when_the_core_restarts() {
    let dir = tmp("recover");
    let data = dir.join("d");
    let (a, b);
    {
        let core = start(&data);
        a = core.submit("5000", "a", 60_000).unwrap();
        b = core.submit("5000", "b", 60_000).unwrap();
        assert!(wait(5, || state(&core, &a) == "RUNNING"
            && state(&core, &b) == "RUNNING"));
        core.shutdown();
    }
    {
        let c = Connection::open(data.join("jarvis.db")).unwrap();
        c.execute("UPDATE tasks SET state='PAUSED' WHERE id=?1", [&a])
            .unwrap();
        c.execute(
            "UPDATE tasks SET state='CANCEL_REQUESTED' WHERE id=?1",
            [&b],
        )
        .unwrap();
        c.execute("UPDATE tasks SET deadline = 4102444800000", [])
            .unwrap();
    }
    let core = start(&data);
    assert!(
        wait(10, || state(&core, &b) == "CANCELLED"),
        "the cancellation the owner asked for is honoured: {}",
        state(&core, &b)
    );
    assert!(
        wait(40, || state(&core, &a) == "DONE"),
        "an interrupted paused task is run again, not lost: {}",
        state(&core, &a)
    );
    assert_eq!(core.done_events(&b), 0);
    core.shutdown();
}

#[test]
fn the_project_list_counts_finished_tasks_so_a_project_can_show_its_progress() {
    let core = start(&tmp("projdone").join("d"));
    let empty = core.create_project("empty").unwrap();
    let p = core.create_project("work").unwrap();
    let quick = core.submit("50", "quick", 30_000).unwrap();
    let slow = core.submit("6000", "slow", 30_000).unwrap();
    core.link_task(&p, &quick, "Quick").unwrap();
    core.link_task(&p, &slow, "Slow").unwrap();
    assert!(wait(10, || state(&core, &quick) == "DONE"));
    let list = core.list_projects().unwrap();
    let row = |id: &str| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(row(&p)["tasks"], 2);
    assert_eq!(row(&p)["tasks_done"], 1, "one finished, one still running");
    assert_eq!(row(&empty)["tasks"], 0);
    assert_eq!(row(&empty)["tasks_done"], 0);
    core.shutdown();
}

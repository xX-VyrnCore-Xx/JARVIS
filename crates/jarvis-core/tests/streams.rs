//! Event streams, snapshots and request de-duplication over the real IPC (REQ-COMMUNICATION-003,
//! REQ-UX-001): a client can disconnect at any moment and rebuild its view from the core alone.

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jstr-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c.max_active = 2;
    c.max_queue = 64;
    Core::start(c, Gate::default()).unwrap()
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

fn call(cl: &mut Client, method: &str, key: &str, text: &str) -> (String, String) {
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, key, 10_000);
    r.payload = text.as_bytes().to_vec();
    let resp = cl.call(&r).unwrap();
    (
        resp.status,
        String::from_utf8_lossy(&resp.payload).into_owned(),
    )
}

fn subscribe(dir: &Path, cursor: i64) -> Client {
    let mut cl = Client::connect(dir, "owner").unwrap();
    let mut r = jarvis_ipc::request("sub", "owner", "events.subscribe", "", 60_000);
    r.payload = cursor.to_string().into_bytes();
    cl.subscribe(&r).unwrap();
    cl
}

/// Frames until `until` has elapsed; returns the events seen and the last cursor.
fn collect(cl: &mut Client, window: Duration, out: &mut Vec<i64>) -> i64 {
    cl.set_read_timeout(Some(Duration::from_millis(150)));
    let t = Instant::now();
    let mut cursor = -1;
    while t.elapsed() < window {
        let Ok(f) = cl.next_frame() else { continue };
        assert_eq!(f.status, "OK", "{}", f.message);
        if f.message == "end" {
            break;
        }
        let v: Value = serde_json::from_slice(&f.payload).unwrap();
        for e in v["events"].as_array().unwrap() {
            out.push(e["gseq"].as_i64().unwrap());
        }
        cursor = v["cursor"].as_i64().unwrap();
    }
    cursor
}

fn serve(tag: &str) -> (Arc<Core>, PathBuf, jarvis_core::IpcService) {
    let dir = tmp(tag);
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    (core, dir.join("ipc"), svc)
}

#[test]
fn test_communication_003_a_client_that_keeps_disconnecting_sees_every_event_once_in_order() {
    let (core, ipc, svc) = serve("resume");
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (core, stop) = (core.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut i = 0;
            while !stop.load(Ordering::SeqCst) {
                let _ = core.submit("5", &format!("w{i}"), 30_000);
                i += 1;
                std::thread::sleep(Duration::from_millis(7));
            }
        })
    };
    let mut snap_client = Client::connect(&ipc, "owner").unwrap();
    let (st, snap) = call(&mut snap_client, "get.snapshot", "", "");
    assert_eq!(st, "OK");
    let start_cursor = serde_json::from_str::<Value>(&snap).unwrap()["cursor"]
        .as_i64()
        .unwrap();
    let mut seen: Vec<i64> = vec![];
    let mut cursor = start_cursor;
    // At least 12 disconnecting rounds; on a slow machine (a loaded Windows runner writes far fewer
    // events per second) keep going, up to 30 s, until the load is real (the assertion below is unchanged).
    let began = Instant::now();
    let mut round = 0u64;
    while round < 12
        || (began.elapsed() < Duration::from_secs(30)
            && core
                .store()
                .log_after(start_cursor, 100)
                .map_or(true, |l| l.len() <= 50))
    {
        round += 1;
        let mut cl = subscribe(&ipc, cursor);
        let window = Duration::from_millis(80 + (round * 37) % 200);
        let c = collect(&mut cl, window, &mut seen);
        if c >= 0 {
            cursor = c;
        }
        drop(cl); // vanishes mid-stream, no goodbye
    }
    stop.store(true, Ordering::SeqCst);
    writer.join().unwrap();
    // Queued work can still produce events after the writer stops, even when inflight is zero.
    // Pick a fixed log watermark while the core continues processing those tasks.
    let want: Vec<i64> = core
        .store()
        .log_after(start_cursor, 1_000_000)
        .unwrap()
        .into_iter()
        .map(|e| e.gseq)
        .collect();
    // Drain what is left from the last cursor, until everything logged has arrived (a loaded CI
    // machine can need more than one short window) or a generous deadline passes.
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    let watermark = *want.last().expect("the writer produced events");
    while cursor < watermark && Instant::now() < deadline {
        let mut cl = subscribe(&ipc, cursor);
        let c = collect(&mut cl, Duration::from_millis(600), &mut seen);
        if c >= 0 {
            cursor = c;
        }
    }
    assert!(
        want.len() > 50,
        "the test must have produced a real load ({})",
        want.len()
    );
    assert_eq!(
        seen.get(..want.len()),
        Some(want.as_slice()),
        "every event after the snapshot exactly once, in order"
    );
    assert!(
        seen.windows(2).all(|w| w[1] == w[0] + 1),
        "positions are consecutive"
    );
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn a_snapshot_cursor_matches_exactly_what_the_snapshot_shows() {
    let (core, ipc, svc) = serve("snap");
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (core, stop) = (core.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut i = 0;
            while !stop.load(Ordering::SeqCst) {
                let _ = core.submit("2", &format!("s{i}"), 30_000);
                i += 1;
                std::thread::sleep(Duration::from_millis(3));
            }
        })
    };
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    for _ in 0..25 {
        let (_, s) = call(&mut cl, "get.snapshot", "", "");
        let v: Value = serde_json::from_str(&s).unwrap();
        let cursor = v["cursor"].as_i64().unwrap();
        let shown: std::collections::BTreeSet<String> = v["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect();
        let queued_by_cursor: std::collections::BTreeSet<String> = core
            .store()
            .log_after(0, 1_000_000)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "task.queued" && e.gseq <= cursor)
            .map(|e| e.aggregate_id)
            .collect();
        assert!(v["tasks"].as_array().unwrap().len() < 100);
        assert_eq!(
            shown, queued_by_cursor,
            "tasks shown are exactly those queued up to the cursor"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    stop.store(true, Ordering::SeqCst);
    writer.join().unwrap();
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn test_ux_001_the_core_finishes_work_without_any_client_and_a_new_client_recovers_the_status() {
    let (core, ipc, svc) = serve("noui");
    let id = core.submit("300", "no-ui", 30_000).unwrap();
    // Nobody is connected while it runs and completes.
    assert!(wait(10, || core.task_state(&id).unwrap() == "DONE"));
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let (_, s) = call(&mut cl, "get.snapshot", "", "");
    let v: Value = serde_json::from_str(&s).unwrap();
    let t = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id.as_str())
        .unwrap();
    assert_eq!(t["state"], "DONE");
    assert_eq!(v["state"], "READY");
    assert_eq!(v["proactive_enabled"], false);
    // The event history is there too.
    let mut sub = subscribe(&ipc, 0);
    let mut seen = vec![];
    collect(&mut sub, Duration::from_millis(500), &mut seen);
    let kinds: Vec<String> = core
        .store()
        .log_after(0, 1000)
        .unwrap()
        .into_iter()
        .filter(|e| {
            e.aggregate_id == id
                && matches!(
                    e.kind.as_str(),
                    "task.queued" | "task.running" | "task.done"
                )
        })
        .map(|e| e.kind)
        .collect();
    assert_eq!(kinds, ["task.queued", "task.running", "task.done"]);
    assert!(!seen.is_empty());
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn a_stream_can_be_cancelled_and_the_connection_keeps_working() {
    let (core, ipc, svc) = serve("cancel");
    core.submit("5", "c1", 30_000).unwrap();
    let mut cl = subscribe(&ipc, 0);
    cl.set_read_timeout(Some(Duration::from_secs(5)));
    let first = cl.next_frame().unwrap();
    assert_eq!(first.status, "OK");
    cl.cancel_stream().unwrap();
    let mut ended = false;
    for _ in 0..50 {
        let f = cl.next_frame().unwrap();
        if f.message == "end" {
            ended = true;
            break;
        }
    }
    assert!(ended, "the stream ends with an explicit end frame");
    assert_eq!(call(&mut cl, "ping", "", ""), ("OK".into(), "pong".into()));
    // A second stream on the same connection works too.
    let mut r = jarvis_ipc::request("sub2", "owner", "events.subscribe", "", 60_000);
    r.payload = b"0".to_vec();
    cl.subscribe(&r).unwrap();
    assert_eq!(cl.next_frame().unwrap().status, "OK");
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn bad_cursors_are_refused_and_idle_streams_send_heartbeats() {
    let (core, ipc, svc) = serve("cursor");
    let task = core.submit("5", "x", 30_000).unwrap();
    assert!(wait(5, || core.task_state(&task).unwrap() == "DONE"));
    let head = core.store().log_head().unwrap();
    for bad in [
        format!("{}", head + 1),
        "-1".to_string(),
        "abc".to_string(),
        "999999999".to_string(),
    ] {
        let mut cl = Client::connect(&ipc, "owner").unwrap();
        let mut r = jarvis_ipc::request("b", "owner", "events.subscribe", "", 10_000);
        r.payload = bad.clone().into_bytes();
        cl.subscribe(&r).unwrap();
        let f = cl.next_frame().unwrap();
        assert_eq!(f.status, "INVALID_ARGUMENT", "{bad}");
    }
    // At the head and idle: an empty frame arrives on its own.
    let mut cl = subscribe(&ipc, head);
    cl.set_read_timeout(Some(Duration::from_secs(5)));
    let t = Instant::now();
    let f = cl.next_frame().unwrap();
    let v: Value = serde_json::from_slice(&f.payload).unwrap();
    assert!(v["events"].as_array().unwrap().is_empty() && v["cursor"] == head);
    assert!(t.elapsed() < Duration::from_secs(4));
    // The head itself is accepted and delivers nothing old.
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn a_consumer_that_stops_reading_is_dropped_without_hurting_anyone_else() {
    let (core, ipc, svc) = serve("slow");
    // About 80 MB of events: far more than any socket buffer.
    core.store()
        .write(|tx| {
            for i in 0..40_000 {
                jarvis_store::events::publish_in(
                    tx,
                    &format!("bulk-{}", i % 7),
                    "bulk.event",
                    &vec![b'x'; 2_000],
                )?;
            }
            Ok(())
        })
        .unwrap();
    let mut slow = subscribe(&ipc, 0); // never reads
    let mut other = Client::connect(&ipc, "owner").unwrap();
    let t = Instant::now();
    for _ in 0..50 {
        assert_eq!(
            call(&mut other, "ping", "", ""),
            ("OK".into(), "pong".into())
        );
    }
    assert!(
        t.elapsed() < Duration::from_secs(2),
        "other clients are not slowed down"
    );
    std::thread::sleep(Duration::from_secs(9)); // longer than twice the write timeout
    slow.set_read_timeout(Some(Duration::from_secs(3)));
    let mut frames = 0;
    let mut closed = false;
    for _ in 0..200 {
        match slow.next_frame() {
            Ok(f) if f.message == "end" || f.message == "dropped" => {
                closed = true;
                break;
            }
            Ok(_) => frames += 1,
            Err(_) => {
                closed = true;
                break;
            }
        }
    }
    assert!(
        closed,
        "the server closed the slow consumer's stream ({frames} frames were buffered)"
    );
    assert!(
        frames < 80,
        "the server did not push the whole log into a client that was not reading ({frames})"
    );
    assert_eq!(
        call(&mut other, "ping", "", ""),
        ("OK".into(), "pong".into())
    );
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn test_communication_003_the_same_request_never_runs_twice_even_across_a_restart() {
    let dir = tmp("idem");
    let data = dir.join("d");
    let tasks = |core: &Core| -> i64 {
        core.store()
            .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)))
            .unwrap()
    };
    let first_id;
    {
        let core = start(&data);
        let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
        let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
        let (st, id) = call(&mut cl, "task.submit", "key-1", "30");
        assert_eq!(st, "OK");
        for _ in 0..3 {
            assert_eq!(
                call(&mut cl, "task.submit", "key-1", "30"),
                ("OK".into(), id.clone())
            );
        }
        assert_eq!(tasks(&core), 1);
        // The same key for something else is a mistake the caller must hear about.
        let (st, _) = call(&mut cl, "task.submit", "key-1", "31");
        assert_eq!(st, "INVALID_ARGUMENT");
        let (st, _) = call(&mut cl, "task.submit.background", "key-1", "30");
        assert_eq!(st, "INVALID_ARGUMENT");
        assert_eq!(tasks(&core), 1);
        // A failed request is not remembered: the same key can be used again.
        let (st, _) = call(&mut cl, "task.submit", "key-bad", "has\nnewline");
        assert_eq!(st, "INVALID_ARGUMENT");
        let (st, _) = call(&mut cl, "task.submit", "key-bad", "30");
        assert_eq!(st, "OK");
        assert_eq!(tasks(&core), 2);
        first_id = id;
        svc.stop("owner");
        core.shutdown();
    }
    // A new process, a new session: the answer is still the original one.
    let core = start(&data);
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    assert_eq!(
        call(&mut cl, "task.submit", "key-1", "30"),
        ("OK".into(), first_id)
    );
    assert_eq!(tasks(&core), 2);
    // Entries expire after a day.
    core.store()
        .write(|tx| {
            tx.execute(
                "UPDATE api_idempotency SET created_at = created_at - 90000000",
                [],
            )
        })
        .unwrap();
    let (st, id2) = call(&mut cl, "task.submit", "key-1", "31");
    assert_eq!((st.as_str(), tasks(&core)), ("OK", 3), "{id2}");
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn identical_requests_sent_at_the_same_moment_run_once() {
    let dir = tmp("race");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let ipc = dir.join("ipc");
    let results: Vec<(String, String)> = (0..8)
        .map(|_| {
            let ipc = ipc.clone();
            std::thread::spawn(move || {
                let mut cl = Client::connect(&ipc, "owner").unwrap();
                call(&mut cl, "task.submit", "same-key", "20")
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .collect();
    let ok: Vec<&String> = results
        .iter()
        .filter(|r| r.0 == "OK")
        .map(|r| &r.1)
        .collect();
    assert!(!ok.is_empty());
    assert!(
        ok.iter().all(|id| *id == ok[0]),
        "every success carries the same task id: {results:?}"
    );
    assert!(
        results
            .iter()
            .all(|r| r.0 == "OK" || r.0 == "RESOURCE_EXHAUSTED"),
        "{results:?}"
    );
    let n: i64 = core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(n, 1);
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn a_change_committed_while_the_snapshot_is_read_is_not_half_shown() {
    let (core, _ipc, svc) = serve("snaphook");
    let before = core.submit("5", "before", 30_000).unwrap();
    assert!(wait(5, || core.store().log_head().unwrap() >= 1));
    let during = std::cell::RefCell::new(String::new());
    let text = jarvis_core::api::snapshot_with(&core, &|| {
        *during.borrow_mut() = core.submit("5", "during", 30_000).unwrap();
    })
    .unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    let ids: Vec<&str> = v["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&before.as_str()));
    assert!(
        !ids.contains(&during.borrow().as_str()),
        "a task committed after the cursor was read must not appear: the cursor would then skip its events"
    );
    // The next snapshot has it, and streaming from the first cursor delivers its events.
    let again: Value = serde_json::from_str(&jarvis_core::api::snapshot(&core).unwrap()).unwrap();
    assert!(again["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["id"] == during.borrow().as_str()));
    assert!(again["cursor"].as_i64() > v["cursor"].as_i64());
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn the_host_state_is_available_to_clients_that_want_to_lower_their_own_load() {
    let (core, ipc, svc) = serve("host");
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let (st, body) = call(&mut cl, "get.host", "", "");
    assert_eq!(st, "OK");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(
        ["NORMAL", "REDUCED", "PAUSED"].contains(&v["level"].as_str().unwrap()),
        "{v}"
    );
    for k in ["pressure", "thermal"] {
        assert!(v[k].is_string(), "{k}");
    }
    assert!(v["swap_used_mib"].is_number());
    let (_, snap) = call(&mut cl, "get.snapshot", "", "");
    let s: Value = serde_json::from_str(&snap).unwrap();
    assert_eq!(
        s["host"]["level"], v["level"],
        "the snapshot carries the same host state"
    );
    svc.stop("owner");
    core.shutdown();
}

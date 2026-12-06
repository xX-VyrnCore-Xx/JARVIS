//! Capture permissions and the data controls (REQ-PRIVACY-002, core side of REQ-AMBIENT-ASSISTANT-002).
//! Real core and database; the capture source is a counting stand-in, so nothing here records anything.

use jarvis_contracts::ErrorCode;
use jarvis_core::capture::{CaptureSource, Poll, DELETE_PHRASE};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use jarvis_store::rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jcap-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[derive(Default)]
struct Counts {
    opens: AtomicUsize,
    closes: AtomicUsize,
    frames: AtomicUsize,
}

/// A source that produces a frame every 10 ms, `limit` frames at most.
struct Fake {
    c: Arc<Counts>,
    limit: usize,
    busy: bool,
}

impl Fake {
    fn new(c: &Arc<Counts>, limit: usize) -> Self {
        Fake {
            c: c.clone(),
            limit,
            busy: false,
        }
    }
}

impl CaptureSource for Fake {
    fn open(&mut self) -> Result<(), jarvis_contracts::JarvisError> {
        self.c.opens.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn poll(&mut self, wait: Duration) -> Poll {
        std::thread::sleep(if self.busy {
            wait
        } else {
            Duration::from_millis(10)
        });
        if self.c.frames.load(Ordering::SeqCst) >= self.limit {
            return Poll::End;
        }
        self.c.frames.fetch_add(1, Ordering::SeqCst);
        Poll::Frame(vec![7; 4])
    }
    fn close(&mut self) {
        self.c.closes.fetch_add(1, Ordering::SeqCst);
    }
}

struct Broken {
    c: Arc<Counts>,
}

impl CaptureSource for Broken {
    fn open(&mut self) -> Result<(), jarvis_contracts::JarvisError> {
        self.c.opens.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn poll(&mut self, _: Duration) -> Poll {
        Poll::Error(jarvis_contracts::JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            "synthetic microphone failure at /private/test/audio",
        ))
    }

    fn close(&mut self) {
        self.c.closes.fetch_add(1, Ordering::SeqCst);
    }
}

fn session_rows(core: &Core) -> i64 {
    core.store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM capture_sessions", [], |r| r.get(0)))
        .unwrap()
}

fn kinds(core: &Core) -> Vec<String> {
    core.store()
        .log_after(0, 10_000)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect()
}

#[test]
fn test_ambient_assistant_002_without_a_live_grant_the_source_is_never_opened() {
    let core = start(&tmp("denied").join("d"));
    let c = Arc::new(Counts::default());
    let run = |core: &Core, kind: &str, scope: &str| {
        core.run_capture(kind, scope, &mut Fake::new(&c, 5), &mut |_| true)
    };
    // Never asked.
    assert_eq!(
        run(&core, "screen", "*").unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Denied, then revoked.
    core.set_permission("screen", "*", "deny", None).unwrap();
    assert_eq!(
        run(&core, "screen", "*").unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    core.set_permission("microphone", "*", "revoke", None)
        .unwrap();
    assert_eq!(
        run(&core, "microphone", "*").unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Expired.
    core.set_permission("accessibility", "*", "grant", Some(30))
        .unwrap();
    std::thread::sleep(Duration::from_millis(60));
    let e = run(&core, "accessibility", "*").unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
    assert!(e.message.contains("expired"), "{}", e.message);
    // Permission for one kind is no permission for another.
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    assert!(run(&core, "screen", "*").is_err());
    assert_eq!(
        (
            c.opens.load(Ordering::SeqCst),
            c.frames.load(Ordering::SeqCst),
            session_rows(&core)
        ),
        (0, 0, 0),
        "a refused capture opens nothing and leaves no trace of a capture"
    );
    core.shutdown();
}

#[test]
fn a_granted_capture_is_visible_while_it_runs_and_closed_every_time() {
    let core = start(&tmp("visible").join("d"));
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    let c = Arc::new(Counts::default());
    let (core2, c2) = (core.clone(), c.clone());
    let h = std::thread::spawn(move || {
        core2.run_capture("microphone", "*", &mut Fake::new(&c2, 30), &mut |_| true)
    });
    assert!(wait(5, || session_rows(&core) == 1
        && c.frames.load(Ordering::SeqCst) > 2));
    let snap: Value = serde_json::from_str(&jarvis_core::api::snapshot(&core).unwrap()).unwrap();
    let active = snap["capture"]["active"].as_array().unwrap();
    assert_eq!(
        (active.len(), active[0]["kind"].as_str()),
        (1, Some("microphone"))
    );
    assert_eq!(snap["capture"]["permissions"][0]["state"], "GRANTED");
    let r = h.join().unwrap().unwrap();
    assert_eq!((r.frames, r.reason.as_str()), (30, "source ended"));
    let snap: Value = serde_json::from_str(&jarvis_core::api::snapshot(&core).unwrap()).unwrap();
    assert_eq!(snap["capture"]["active"].as_array().unwrap().len(), 0);
    assert_eq!(
        (
            c.opens.load(Ordering::SeqCst),
            c.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    let k = kinds(&core);
    assert!(
        k.contains(&"capture.started".to_string()) && k.contains(&"capture.stopped".to_string()),
        "{k:?}"
    );

    // The consumer asking to stop, and a consumer that panics, both close the source and the record.
    let r = core
        .run_capture("microphone", "*", &mut Fake::new(&c, 1000), &mut |_| false)
        .unwrap();
    assert_eq!(r.reason, "stopped by the consumer");
    let (core3, c3) = (core.clone(), c.clone());
    let p = std::thread::spawn(move || {
        let _ = core3.run_capture("microphone", "*", &mut Fake::new(&c3, 1000), &mut |_| {
            panic!("boom")
        });
    })
    .join();
    assert!(p.is_err());
    assert_eq!(
        c.opens.load(Ordering::SeqCst),
        c.closes.load(Ordering::SeqCst),
        "every open is closed"
    );
    let open: i64 = core
        .store()
        .read(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM capture_sessions WHERE ended_at IS NULL",
                [],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert_eq!(open, 0, "no capture is left marked as running");
    core.shutdown();
}

#[test]
fn a_capture_source_error_is_returned_but_redacted_from_persisted_state() {
    let core = start(&tmp("source-error").join("d"));
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    let counts = Arc::new(Counts::default());
    let error = core
        .run_capture(
            "microphone",
            "*",
            &mut Broken { c: counts.clone() },
            &mut |_| true,
        )
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::CapabilityUnavailable);
    assert!(error.message.contains("/private/test/audio"));
    assert_eq!(
        (
            counts.opens.load(Ordering::SeqCst),
            counts.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    let reason: String = core
        .store()
        .read(|c| {
            c.query_row(
                "SELECT end_reason FROM capture_sessions ORDER BY rowid DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert_eq!(reason, "source failed");
    core.shutdown();
}

#[test]
fn test_ambient_assistant_002_revoking_stops_a_running_capture_at_once() {
    let core = start(&tmp("revoke").join("d"));
    core.set_permission("screen", "*", "grant", None).unwrap();
    let c = Arc::new(Counts::default());
    let (core2, c2) = (core.clone(), c.clone());
    let h = std::thread::spawn(move || {
        core2.run_capture("screen", "*", &mut Fake::new(&c2, usize::MAX), &mut |_| {
            true
        })
    });
    assert!(wait(5, || c.frames.load(Ordering::SeqCst) > 3));
    let t = Instant::now();
    core.set_permission("screen", "*", "revoke", None).unwrap();
    let r = h.join().unwrap().unwrap();
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "stopped in {:?}",
        t.elapsed()
    );
    assert_eq!(r.reason, "permission revoked");
    let after = c.frames.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        c.frames.load(Ordering::SeqCst),
        after,
        "nothing is read after the stop"
    );
    assert_eq!(
        (
            c.opens.load(Ordering::SeqCst),
            c.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    assert!(core
        .run_capture("screen", "*", &mut Fake::new(&c, 5), &mut |_| true)
        .is_err());
    assert_eq!(
        c.opens.load(Ordering::SeqCst),
        1,
        "no new open after the revocation"
    );
    // Revoking one permission does not stop another kind.
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    let (core2, c2) = (core.clone(), c.clone());
    let h = std::thread::spawn(move || {
        core2.run_capture("microphone", "*", &mut Fake::new(&c2, 60), &mut |_| true)
    });
    std::thread::sleep(Duration::from_millis(60));
    core.set_permission("screen", "*", "revoke", None).unwrap();
    assert_eq!(h.join().unwrap().unwrap().reason, "source ended");
    core.shutdown();
}

#[test]
fn a_grant_that_expires_while_streaming_ends_the_capture() {
    let core = start(&tmp("expire").join("d"));
    core.set_permission("microphone", "*", "grant", Some(400))
        .unwrap();
    let c = Arc::new(Counts::default());
    let t = Instant::now();
    let r = core
        .run_capture("microphone", "*", &mut Fake::new(&c, 300), &mut |_| true)
        .unwrap();
    assert_eq!(r.reason, "permission no longer valid");
    assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    // A TTL is capped at 30 days, never silently unlimited.
    core.set_permission("microphone", "*", "grant", Some(i64::MAX))
        .unwrap();
    let exp: i64 = core
        .store()
        .read(|c| {
            c.query_row(
                "SELECT expires_at FROM permissions WHERE kind='microphone'",
                [],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert!(exp - jarvis_contracts::now_unix_ms() <= 30 * 24 * 3_600_000 + 1000);
    core.shutdown();
}

#[test]
fn the_stop_control_works_while_the_source_is_busy_and_unknown_ids_are_refused() {
    let core = start(&tmp("stop").join("d"));
    core.set_permission("screen", "*", "grant", None).unwrap();
    let c = Arc::new(Counts::default());
    let (core2, c2) = (core.clone(), c.clone());
    let h = std::thread::spawn(move || {
        let mut f = Fake::new(&c2, usize::MAX);
        f.busy = true; // every poll takes the full wait
        core2.run_capture("screen", "*", &mut f, &mut |_| true)
    });
    assert!(wait(5, || session_rows(&core) == 1));
    let id: String = core
        .store()
        .read(|c| c.query_row("SELECT id FROM capture_sessions", [], |r| r.get(0)))
        .unwrap();
    let t = Instant::now();
    core.stop_capture(&id).unwrap();
    assert_eq!(h.join().unwrap().unwrap().reason, "stopped by the owner");
    assert!(t.elapsed() < Duration::from_millis(500));
    assert_eq!(
        core.stop_capture(&id).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        core.stop_capture("nope").unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    core.shutdown();
}

#[test]
fn folder_permissions_cover_what_is_below_and_a_refusal_beats_a_grant() {
    let core = start(&tmp("folder").join("d"));
    core.set_permission("folder", "/data/docs", "grant", None)
        .unwrap();
    let st = |p: &str| core.permission_state("folder", p).unwrap();
    assert_eq!(st("/data/docs"), "GRANTED");
    assert_eq!(st("/data/docs/a/b.txt"), "GRANTED");
    assert_eq!(
        st("/data/docs2"),
        "NONE",
        "a longer name is not a subfolder"
    );
    assert_eq!(st("/data"), "NONE");
    core.set_permission("folder", "/data/docs/private", "deny", None)
        .unwrap();
    assert_eq!(st("/data/docs/private/x"), "DENIED");
    assert_eq!(st("/data/docs/public"), "GRANTED");
    for bad in ["relative/path", "/a/../etc", "/a/./b", "", "/x\ny"] {
        assert_eq!(
            core.set_permission("folder", bad, "grant", None)
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument,
            "{bad:?}"
        );
    }
    assert!(core
        .set_permission("microphone", "/tmp", "grant", None)
        .is_err());
    assert!(core.set_permission("camera", "*", "grant", None).is_err());
    assert!(core.set_permission("screen", "*", "allow", None).is_err());
    assert!(core
        .set_permission(
            "folder",
            &format!("/data/{}{}", "AKIA", "IOSFODNN7EXAMPLE"),
            "grant",
            None
        )
        .is_err());
    // Revoking the parent stops a capture of a folder below it.
    let c = Arc::new(Counts::default());
    let (core2, c2) = (core.clone(), c.clone());
    let h = std::thread::spawn(move || {
        core2.run_capture(
            "folder",
            "/data/docs/public",
            &mut Fake::new(&c2, usize::MAX),
            &mut |_| true,
        )
    });
    assert!(wait(5, || c.frames.load(Ordering::SeqCst) > 2));
    core.set_permission("folder", "/data/docs", "revoke", None)
        .unwrap();
    assert!(h.join().unwrap().is_ok());
    core.shutdown();
}

#[test]
fn permissions_survive_a_restart_and_a_capture_left_open_by_a_crash_is_closed() {
    let dir = tmp("restart");
    let data = dir.join("d");
    let core = start(&data);
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    core.set_permission("screen", "*", "deny", None).unwrap();
    core.shutdown();
    {
        let c = Connection::open(data.join("jarvis.db")).unwrap();
        c.execute(
            "INSERT INTO capture_sessions(id, kind, scope, started_at) VALUES ('stale', 'microphone', '*', 1)",
            [],
        )
        .unwrap();
    }
    let core = start(&data);
    assert_eq!(core.permission_state("microphone", "*").unwrap(), "GRANTED");
    assert_eq!(core.permission_state("screen", "*").unwrap(), "DENIED");
    let st = core.capture_state().unwrap();
    assert_eq!(
        st["active"].as_array().unwrap().len(),
        0,
        "nothing is capturing after a restart"
    );
    let why: String = core
        .store()
        .read(|c| {
            c.query_row(
                "SELECT end_reason FROM capture_sessions WHERE id='stale'",
                [],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert_eq!(why, "core restarted");
    core.shutdown();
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

#[test]
fn the_owner_controls_permissions_retention_and_data_over_ipc() {
    let dir = tmp("ipc");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let (st, body) = call(
        &mut cl,
        "permission.set",
        "k1",
        &json!({"kind": "microphone", "action": "grant", "ttl_s": 3600}),
    );
    assert_eq!(st, "OK", "{body}");
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["permissions"][0]["state"], "GRANTED");
    let (_, again) = call(
        &mut cl,
        "permission.set",
        "k1",
        &json!({"kind": "microphone", "action": "grant", "ttl_s": 3600}),
    );
    assert_eq!(again, body, "a repeat returns the first answer");
    let (st, _) = call(
        &mut cl,
        "permission.set",
        "k2",
        &json!({"kind": "microphone", "action": "grant", "scope": "/x"}),
    );
    assert_eq!(st, "INVALID_ARGUMENT");
    let (st, body) = call(&mut cl, "get.permissions", "", &json!(""));
    assert_eq!(
        (
            st.as_str(),
            serde_json::from_str::<Value>(&body).unwrap()["permissions"]
                .as_array()
                .unwrap()
                .len()
        ),
        ("OK", 1)
    );
    let (st, _) = call(&mut cl, "capture.stop", "k3", &json!("nope"));
    assert_eq!(st, "INVALID_ARGUMENT");
    let (st, body) = call(
        &mut cl,
        "set.retention",
        "k4",
        &json!({"class": "messages", "days": 30}),
    );
    assert_eq!(st, "OK", "{body}");
    assert_eq!(
        serde_json::from_str::<Value>(&body).unwrap()["messages"],
        30
    );
    assert_eq!(
        call(
            &mut cl,
            "set.retention",
            "k5",
            &json!({"class": "everything", "days": 1})
        )
        .0,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call(
            &mut cl,
            "set.retention",
            "k6",
            &json!({"class": "messages", "days": 0})
        )
        .0,
        "INVALID_ARGUMENT"
    );
    let (st, path) = call(&mut cl, "data.export", "k7", &json!(""));
    assert_eq!(st, "OK", "{path}");
    assert!(Path::new(&path).is_file());
    assert_eq!(
        call(&mut cl, "data.delete", "k8", &json!("yes please")).0,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call(&mut cl, "data.delete", "k9", &json!(DELETE_PHRASE)).0,
        "OK"
    );
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn the_ui_shell_can_look_and_stop_but_never_grant_export_or_delete() {
    let main = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/src/main.rs"),
    )
    .unwrap();
    let line = main
        .lines()
        .find(|l| l.starts_with("const ALLOWED"))
        .unwrap();
    for ok in ["get.permissions", "capture.stop"] {
        assert!(line.contains(&format!("\"{ok}\"")), "{ok}");
    }
    for owner_only in [
        "permission.set",
        "data.export",
        "data.delete",
        "set.retention",
        "set.proactive",
    ] {
        assert!(
            !line.contains(&format!("\"{owner_only}\"")),
            "{owner_only} must not be reachable from the shell"
        );
    }
}

fn seed(core: &Core) -> (String, String) {
    let p = core.create_project("Plans").unwrap();
    core.add_message(
        &p,
        None,
        "user",
        "text",
        "the canary phrase violet-otter-4471",
    )
    .unwrap();
    let a = core
        .add_artifact(
            &p,
            "notes.txt",
            "text/plain",
            b"artifact canary amber-heron-9083",
        )
        .unwrap();
    (p, a)
}

fn db_bytes(data: &Path) -> Vec<u8> {
    let mut all = std::fs::read(data.join("jarvis.db")).unwrap();
    if let Ok(w) = std::fs::read(data.join("jarvis.db-wal")) {
        all.extend(w);
    }
    all
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

#[test]
fn test_privacy_002_the_owner_can_export_everything_they_stored_and_nothing_secret() {
    let dir = tmp("export");
    let core = start(&dir.join("d"));
    seed(&core);
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    core.store()
        .write(|tx| {
            tx.execute(
                "INSERT INTO connectors(name, scopes, state, credential_id, created_at) VALUES ('mail', 'read', 'ACTIVE', 'connector:mail', 1)",
                [],
            )
        })
        .unwrap();
    let path = core.export_to(&dir.join("out")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            std::fs::metadata(dir.join("out"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
    }
    let text = std::fs::read_to_string(&path).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["format"], "jarvis-export-v1");
    assert!(
        text.contains("violet-otter-4471"),
        "message content is exported"
    );
    let art = &v["projects"][0]["artifacts"][0];
    assert_eq!(
        jarvis_core::workspace::b64_decode(art["content_b64"].as_str().unwrap()).unwrap(),
        b"artifact canary amber-heron-9083"
    );
    assert_eq!(v["permissions"][0]["kind"], "microphone");
    assert_eq!(v["connectors"][0]["name"], "mail");
    assert!(
        !text.contains("connector:mail"),
        "no credential reference in the export"
    );
    // A long conversation is exported whole, not only what the screen shows.
    let p = v["projects"][0]["id"].as_str().unwrap().to_string();
    let conv = v["projects"][0]["conversations"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for i in 0..230 {
        core.add_message(&p, Some(&conv), "user", "text", &format!("m{i}"))
            .unwrap();
    }
    let v2: Value = serde_json::from_str(
        &std::fs::read_to_string(core.export_to(&dir.join("out")).unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(
        v2["projects"][0]["conversations"][0]["messages"]
            .as_array()
            .unwrap()
            .len(),
        231
    );
    core.shutdown();
}

#[test]
fn test_privacy_002_deleting_needs_the_phrase_and_leaves_no_content_behind() {
    let dir = tmp("delete");
    let data = dir.join("d");
    let core = start(&data);
    let (_p, _a) = seed(&core);
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    core.set_retention("messages", Some(90)).unwrap();
    let before = db_bytes(&data);
    assert!(
        contains(&before, "violet-otter-4471") && contains(&before, "amber-heron-9083"),
        "the canary is stored"
    );
    for wrong in ["", "delete my data", "DELETE MY DATA ", "yes"] {
        assert_eq!(
            core.delete_my_data(wrong).unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }
    assert_eq!(
        core.list_projects().unwrap().as_array().unwrap().len(),
        1,
        "refusals delete nothing"
    );
    let r = core.delete_my_data(DELETE_PHRASE).unwrap();
    assert_eq!(
        (r["projects"].as_u64(), r["objects"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(core.list_projects().unwrap().as_array().unwrap().len(), 0);
    let objs: i64 = core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM objects", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(objs, 0);
    let after = db_bytes(&data);
    assert!(
        !contains(&after, "violet-otter-4471") && !contains(&after, "amber-heron-9083"),
        "deleted content is scrubbed from the file"
    );
    // Settings stay; the audit trail records that a deletion happened, with counts only.
    assert_eq!(core.permission_state("microphone", "*").unwrap(), "GRANTED");
    assert_eq!(core.retention().unwrap()["messages"], 90);
    let ev = core.store().log_after(0, 10_000).unwrap();
    let del = ev
        .iter()
        .find(|e| e.kind == "data.deleted")
        .expect("deletion is recorded");
    assert!(!String::from_utf8_lossy(&del.payload).contains("violet"));
    core.shutdown();
}

#[test]
fn retention_removes_old_content_only_for_classes_the_owner_configured() {
    let dir = tmp("retention");
    let data = dir.join("d");
    let core = start(&data);
    let (p, _) = seed(&core);
    let now = jarvis_contracts::now_unix_ms();
    let day = 86_400_000;
    // Age the stored message by 40 days and add a finished capture from 40 days ago.
    core.store()
        .write(|tx| {
            tx.execute("UPDATE messages SET created_at = created_at - ?1", [40 * day])?;
            tx.execute(
                "INSERT INTO capture_sessions(id, kind, scope, started_at, ended_at, end_reason) VALUES ('old', 'microphone', '*', ?1, ?1, 'done')",
                [now - 40 * day],
            )?;
            tx.execute(
                "INSERT INTO capture_sessions(id, kind, scope, started_at, ended_at, end_reason) VALUES ('new', 'microphone', '*', ?1, ?1, 'done')",
                [now - day],
            )?;
            Ok(())
        })
        .unwrap();
    let msgs = |core: &Core| {
        core.project_view(&p).unwrap()["conversations"][0]["messages"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(
        core.apply_retention(now).unwrap(),
        json!({}),
        "nothing configured, nothing removed"
    );
    assert_eq!((msgs(&core), session_rows(&core)), (1, 2));
    core.set_retention("messages", Some(30)).unwrap();
    core.set_retention("capture_history", Some(30)).unwrap();
    let r = core.apply_retention(now).unwrap();
    assert_eq!(
        (r["messages"].as_u64(), r["capture_history"].as_u64()),
        (Some(1), Some(1))
    );
    assert_eq!(session_rows(&core), 1, "the recent capture record stays");
    assert!(
        !contains(&db_bytes(&data), "violet-otter-4471"),
        "expired content is gone from the file too"
    );
    assert_eq!(
        core.project_view(&p).unwrap()["artifacts"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "other classes are untouched"
    );
    // Turning retention off keeps everything from then on.
    core.set_retention("messages", None).unwrap();
    assert!(core.retention().unwrap()["messages"].is_null());
    assert!(core.set_retention("nonsense", Some(1)).is_err());
    assert!(core.set_retention("messages", Some(0)).is_err());
    assert!(core.set_retention("messages", Some(4000)).is_err());
    core.shutdown();
}

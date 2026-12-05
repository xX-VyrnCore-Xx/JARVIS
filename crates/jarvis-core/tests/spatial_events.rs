//! REQ-SPATIAL-900: a mock spatial client consumes the core's real event stream. Real core, real
//! socket and worker, synthetic data only.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_devices::spatial::EventClient;
use jarvis_ipc::Client;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jsp-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(data: &Path) -> std::sync::Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

/// Read frames from the socket for `window` and give each to the client, as a headset would.
fn follow(ipc: &Path, cursor: i64, client: &mut EventClient, window: Duration) {
    let mut cl = Client::connect(ipc, "owner").unwrap();
    let mut r = jarvis_ipc::request("sub", "owner", "events.subscribe", "", 60_000);
    r.payload = cursor.to_string().into_bytes();
    cl.subscribe(&r).unwrap();
    cl.set_read_timeout(Some(Duration::from_millis(150)));
    let t = Instant::now();
    while t.elapsed() < window {
        let Ok(f) = cl.next_frame() else { continue };
        assert_eq!(f.status, "OK", "{}", f.message);
        if f.message == "end" {
            break;
        }
        client
            .consume(std::str::from_utf8(&f.payload).unwrap())
            .unwrap();
    }
}

#[test]
fn test_spatial_900_a_mock_spatial_client_follows_the_live_core_events_without_their_text() {
    let core = start(&tmp("data"));
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();

    // Real tasks, and an event of another kind carrying text a headset must never receive.
    let a = core.submit("5", "k-a", 30_000).unwrap();
    let b = core.submit("5", "k-b", 30_000).unwrap();
    core.store()
        .write(|tx| {
            jarvis_store::events::publish_in(tx, "conv-1", "conversation.turn", b"PRIVATE-TEXT")
                .map(|_| ())
        })
        .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while core.health().inflight > 0
        || core.task_state(&a).unwrap() != "DONE"
        || core.task_state(&b).unwrap() != "DONE"
    {
        assert!(Instant::now() < until, "the tasks never finished");
        std::thread::sleep(Duration::from_millis(20));
    }

    // A client that starts from nothing sees both tasks done and ignores the conversation event.
    let mut live = EventClient::new();
    follow(&ipc, 0, &mut live, Duration::from_millis(800));
    assert_eq!(live.scene().len(), 2);
    assert_eq!(live.scene()[&a].state, "done");
    assert_eq!(live.scene()[&b].state, "done");
    assert!(live.ignored() >= 1, "the conversation event is not drawn");
    assert_eq!(live.cursor(), core.store().log_head().unwrap());
    let shown = format!("{:?}", live.scene());
    assert!(!shown.contains("PRIVATE-TEXT"));

    // A client that disconnects and resumes from its own cursor ends in the same scene.
    let mut resumed = EventClient::new();
    follow(&ipc, 0, &mut resumed, Duration::from_millis(100));
    let mid = resumed.cursor();
    follow(&ipc, mid, &mut resumed, Duration::from_millis(800));
    assert_eq!(resumed.scene(), live.scene());
    assert_eq!(resumed.cursor(), live.cursor());

    // The client changed nothing in the core: the log did not grow while it was reading.
    let head = core.store().log_head().unwrap();
    follow(&ipc, head, &mut resumed, Duration::from_millis(300));
    assert_eq!(core.store().log_head().unwrap(), head);

    drop(svc);
    core.shutdown();
}

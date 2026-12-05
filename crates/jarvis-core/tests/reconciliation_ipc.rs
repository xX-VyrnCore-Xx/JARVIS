//! The owner resolves an ambiguous task over the socket (REQ-WORKFLOW-002, TEST-WORKFLOW-002).
//! Real core, real socket, real database; the ambiguity is created the way recovery does.
use jarvis_core::policy::Gate;
use jarvis_core::{recovery, Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jrc-{}-{tag}", std::process::id()));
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

fn call(cl: &mut Client, method: &str, payload: &Value) -> (String, String) {
    let key = if method.starts_with("get") {
        String::new()
    } else {
        jarvis_contracts::new_uuid()
    };
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, &key, 10_000);
    r.payload = payload.to_string().into_bytes();
    let resp = cl.call(&r).unwrap();
    let text = if resp.status == "OK" {
        String::from_utf8_lossy(&resp.payload).into_owned()
    } else {
        resp.message.clone()
    };
    (resp.status, text)
}

#[test]
fn test_workflow_002_the_owner_resolves_an_ambiguous_task_over_the_socket() {
    let core = start(&tmp("data"));
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    let task = core.submit("5000", "long", 60_000).unwrap();
    core.store()
        .write(|tx| {
            recovery::open_reconciliation(tx, &task, "effect intent recorded without a result")
        })
        .unwrap();
    let open = core.open_reconciliations().unwrap();
    assert_eq!(open.len(), 1);
    let id = open[0].id.clone();

    // Refused without touching anything: a bad choice, an unknown id, a missing field.
    for bad in [
        json!({"id": id, "how": "maybe"}),
        json!({"id": "nope", "how": "fail"}),
        json!({"how": "fail"}),
    ] {
        let (st, _) = call(&mut cl, "reconciliation.resolve", &bad);
        assert_ne!(st, "OK", "{bad}");
    }
    assert_eq!(core.open_reconciliations().unwrap().len(), 1);

    // The owner gives up on it: the task fails and nothing is left open.
    let (st, body) = call(
        &mut cl,
        "reconciliation.resolve",
        &json!({"id": id, "how": "fail"}),
    );
    assert_eq!(st, "OK", "{body}");
    assert_eq!(core.task_state(&task).unwrap(), "FAILED");
    assert!(core.open_reconciliations().unwrap().is_empty());

    // A second answer for the same case is refused.
    let (st, _) = call(
        &mut cl,
        "reconciliation.resolve",
        &json!({"id": id, "how": "retry"}),
    );
    assert_ne!(st, "OK");

    drop(cl);
    drop(svc);
    core.shutdown();
}

//! The device view (M10, sixth engine). Real core, real socket, real database, synthetic devices only.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jdv-{}-{tag}", std::process::id()));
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

fn call(cl: &mut Client, method: &str, payload: &Value) -> (String, Value) {
    // Reads ignore the key; the one effectful call below needs it, so a refusal is about the method.
    let key = if method.starts_with("get") {
        String::new()
    } else {
        jarvis_contracts::new_uuid()
    };
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, &key, 10_000);
    r.payload = payload.to_string().into_bytes();
    let resp = cl.call(&r).unwrap();
    // An error carries its text in `message` and no payload.
    let text = if resp.status == "OK" {
        String::from_utf8_lossy(&resp.payload).into_owned()
    } else {
        resp.message.clone()
    };
    (
        resp.status,
        serde_json::from_str(&text).unwrap_or(json!(text)),
    )
}

#[test]
fn paired_devices_are_listed_with_their_state_and_never_their_key_and_nothing_can_be_changed() {
    let core = start(&tmp("data"));
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    // Empty at first, and it says pairing is off and why.
    let (st, v) = call(&mut cl, "get.devices", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["pairing"], "approval");
    assert!(v["reason"].as_str().unwrap().contains("approve"));
    assert!(v["devices"].as_array().unwrap().is_empty());

    // Synthetic devices made by the devices engine itself: pending, approved, expired and revoked.
    let now = jarvis_contracts::now_unix_ms();
    let d = jarvis_devices::Devices::new(core.store());
    let key = |c: char| c.to_string().repeat(64);
    let pending = d
        .request_pairing("Phone", &key('a'), &["notify"], now)
        .unwrap();
    let approved = d
        .request_pairing("Tablet\nname", &key('b'), &["notify", "sync"], now)
        .unwrap();
    let expired = d.request_pairing("Old watch", &key('c'), &[], now).unwrap();
    let revoked = d
        .request_pairing("Lost laptop", &key('d'), &[], now)
        .unwrap();
    d.approve("owner", &approved, now + 3_600_000, now).unwrap();
    d.approve("owner", &expired, now + 1, now).unwrap();
    d.approve("owner", &revoked, now + 3_600_000, now).unwrap();
    d.revoke("owner", &revoked, now).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));

    let (_, v) = call(&mut cl, "get.devices", &json!({}));
    let list = v["devices"].as_array().unwrap();
    assert_eq!(list.len(), 4);
    let state = |id: &str| {
        list.iter()
            .find(|x| x["id"] == id)
            .map(|x| x["state"].as_str().unwrap().to_string())
    };
    assert_eq!(state(&pending).as_deref(), Some("pending"));
    assert_eq!(state(&approved).as_deref(), Some("approved"));
    assert_eq!(state(&expired).as_deref(), Some("expired"));
    assert_eq!(state(&revoked).as_deref(), Some("revoked"));
    let tablet = list.iter().find(|x| x["id"] == approved.as_str()).unwrap();
    assert_eq!(
        tablet["name"], "Tablet name",
        "a line break in a name is cleaned"
    );
    assert_eq!(tablet["capabilities"], json!(["notify", "sync"]));
    // A device's public key is never shown.
    let body = v.to_string();
    for c in ['a', 'b', 'c', 'd'] {
        assert!(!body.contains(&key(c)), "a public key is in the reply");
    }

    // There is no way to pair, approve or revoke over the socket.
    for m in [
        "device.pair",
        "device.approve",
        "device.revoke",
        "devices.approve",
    ] {
        let (st, _) = call(&mut cl, m, &json!({"id": pending}));
        assert_ne!(st, "OK", "{m}");
    }
    assert_eq!(
        d.list()
            .unwrap()
            .iter()
            .find(|x| x.id == pending)
            .unwrap()
            .state,
        jarvis_devices::State::Pending
    );

    drop(cl);
    drop(svc);
    core.shutdown();
}

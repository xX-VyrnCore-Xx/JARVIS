//! API keys (M10). Real core, real socket, real database; the key store is in memory and every key is synthetic.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jcr-{}-{tag}", std::process::id()));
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

fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                files_under(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

#[test]
fn keys_go_to_the_key_store_only_and_are_never_shown_or_written_anywhere_else() {
    use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
    let data = tmp("data");
    let core = start(&data);
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let secret = "synthetic-key-Zq7Xv3mK9pL2";
    let nim = format!("provider:{}", jarvis_core::ai::PROVIDER);

    // Without a key store nothing can be saved, and the view says why.
    let (st, v) = call(&mut cl, "get.credentials", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["keychain"], false);
    assert!(v["reason"].as_str().unwrap().contains("Keychain"));
    let (st, _) = call(
        &mut cl,
        "credential.set",
        &json!({"id": "connector:github", "value": secret}),
    );
    assert_ne!(st, "OK");

    let keys = Arc::new(MemoryKeyStore::default());
    core.attach_credentials(keys.clone());
    let (_, v) = call(&mut cl, "get.credentials", &json!({}));
    assert_eq!(v["keychain"], true);
    let slots = v["slots"].as_array().unwrap();
    assert!(slots.iter().all(|s| s["saved"] == false));
    assert!(slots
        .iter()
        .any(|s| s["id"] == nim.as_str() && s["used_by"].is_string()));
    // Only GitHub has a connector (read only); every other app slot is only a place to keep a key.
    assert!(slots
        .iter()
        .filter(|s| s["group"] == "apps"
            && s["id"] != "connector:github"
            && !s["id"].as_str().unwrap().contains("google-c")
            && s["id"] != "connector:gmail")
        .all(|s| s["used_by"].is_null()));
    assert!(slots
        .iter()
        .any(|s| s["id"] == "connector:github" && s["used_by"].is_string()));

    // Bad input is refused, and the refusal never repeats the key.
    for (id, value) in [
        ("connector:github", "short"),
        ("connector:github", "has a space in it 1234"),
        ("unknown", secret),
    ] {
        let (st, body) = call(
            &mut cl,
            "credential.set",
            &json!({"id": id, "value": value}),
        );
        assert_ne!(st, "OK");
        assert!(!body.to_string().contains(value));
    }
    assert!(keys.get("connector:github").is_err());

    // A good key is stored in the key store, the reply and the view never contain it.
    let (st, body) = call(
        &mut cl,
        "credential.set",
        &json!({"id": "connector:github", "value": secret}),
    );
    assert_eq!(st, "OK");
    assert!(!body.to_string().contains(secret));
    assert_eq!(keys.get("connector:github").unwrap(), secret.as_bytes());
    // The stored key is now a registered secret: the log and the cloud filter hide it by its exact value.
    let (clean, hits) = core.classifier().redact(&format!("echoed back: {secret}"));
    assert!(!clean.contains(secret), "{clean}");
    assert!(hits > 0);
    let (_, v) = call(&mut cl, "get.credentials", &json!({}));
    assert!(!v.to_string().contains(secret));
    let gh = v["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "connector:github")
        .unwrap()
        .clone();
    assert_eq!(gh["saved"], true);

    // It is in no file the core wrote: not the database, not its write-ahead log, not the idempotency record.
    core.shutdown();
    drop(cl);
    drop(svc);
    let mut files = Vec::new();
    files_under(&data, &mut files);
    files_under(&ipc, &mut files);
    assert!(!files.is_empty());
    for f in files {
        let bytes = std::fs::read(&f).unwrap_or_default();
        assert!(
            !contains(&bytes, secret.as_bytes()),
            "the key is in {}",
            f.display()
        );
    }

    // Clearing removes it.
    let core = start(&tmp("data2"));
    let keys = Arc::new(MemoryKeyStore::default());
    keys.put("connector:slack", b"synthetic-token-abcdefgh")
        .unwrap();
    core.attach_credentials(keys.clone());
    assert_eq!(
        core.credentials_view().unwrap()["slots"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["saved"] == true)
            .count(),
        1
    );
    core.credential_clear("connector:slack").unwrap();
    assert!(keys.get("connector:slack").is_err());
    assert!(core.credential_clear("nope").is_err());
    core.shutdown();
}

//! The GitHub connector (M10). Real core, socket and database; GitHub itself is a recorded fixture, never the network.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jgh-{}-{tag}", std::process::id()));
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
fn github_is_read_only_uses_the_saved_key_keeps_few_fields_and_never_leaks_the_key() {
    use jarvis_gateway::transport::{FixtureTransport, Step};
    use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
    let core = start(&tmp("data"));
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let token = "synthetic-gh-token-Qw8Er5Ty2";

    // Not attached, then attached without a key: refused, and nothing reaches the transport.
    let (st, _) = call(&mut cl, "github.check", &json!({}));
    assert_ne!(st, "OK");
    let fixture = Arc::new(FixtureTransport::default());
    core.attach_github(fixture.clone());
    let keys = Arc::new(MemoryKeyStore::default());
    core.attach_credentials(keys.clone());
    let (st, body) = call(&mut cl, "github.check", &json!({}));
    assert_ne!(st, "OK");
    assert!(body.to_string().contains("no GitHub key"));
    assert_eq!(fixture.total_calls(), 0);

    // With a key: the key goes in the Authorization header to api.github.com and nowhere else.
    keys.put("connector:github", token.as_bytes()).unwrap();
    fixture.push(
        "api.github.com/user",
        Step::Respond {
            status: 200,
            body: json!({"login": "octo", "email": "private@example.com", "id": 7}).to_string(),
        },
    );
    let (st, v) = call(&mut cl, "github.check", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v, json!({"connected": true, "login": "octo"}));
    assert!(!v.to_string().contains(token) && !v.to_string().contains("private@example.com"));
    let seen = fixture.requests("api.github.com");
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, "GET");
    assert!(seen[0].url.starts_with("https://api.github.com/user"));
    assert!(seen[0]
        .headers
        .iter()
        .any(|(k, v)| k == "Authorization" && v == &format!("Bearer {token}")));
    assert!(seen[0].body.is_empty());

    // A second call at once is held back; after a moment it works. Repositories keep four fields, cleaned.
    let (st, _) = call(&mut cl, "github.repos", &json!({}));
    assert_ne!(st, "OK");
    std::thread::sleep(std::time::Duration::from_millis(1_100));
    fixture.push(
        "api.github.com/user/repos",
        Step::Respond {
            status: 200,
            body: json!([{"full_name": "octo/ok\nrepo", "private": true, "updated_at": "2026-12-01T00:00:00Z", "open_issues_count": 3, "description": "SECRET DESCRIPTION", "owner": {"email": "x@y.z"}}]).to_string(),
        },
    );
    let (st, v) = call(&mut cl, "github.repos", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(
        v["repos"][0],
        json!({"name": "octo/ok repo", "private": true, "updated_at": "2026-12-01T00:00:00Z", "open_issues": 3})
    );
    assert!(!v.to_string().contains("SECRET DESCRIPTION"));
    assert!(fixture.requests("per_page=20").len() == 1);

    // A refused key is reported without the key or GitHub's text.
    std::thread::sleep(std::time::Duration::from_millis(1_100));
    fixture.push(
        "api.github.com/user",
        Step::Respond {
            status: 401,
            body: format!("bad credentials {token}"),
        },
    );
    let (st, body) = call(&mut cl, "github.check", &json!({}));
    assert_ne!(st, "OK");
    assert!(!body.to_string().contains(token) && !body.to_string().contains("bad credentials"));

    // There is no way to write to GitHub through the core.
    for m in [
        "github.create",
        "github.push",
        "github.issue",
        "github.comment",
        "github.merge",
    ] {
        let (st, _) = call(&mut cl, m, &json!({"repo": "octo/ok", "title": "x"}));
        assert_ne!(st, "OK", "{m}");
    }
    assert_eq!(fixture.total_calls(), 3);

    drop(cl);
    drop(svc);
    core.shutdown();
}

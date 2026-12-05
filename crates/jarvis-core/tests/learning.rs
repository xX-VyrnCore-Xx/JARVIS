//! The learning view (M10, fifth engine). Real core, real socket, real database, synthetic data only.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jln-{}-{tag}", std::process::id()));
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
fn learning_is_visible_without_its_cases_or_settings_and_nothing_is_collected() {
    let data = tmp("data");
    let core = start(&data);
    let ipc = tmp("ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();

    // Empty at first, and it says nothing is collected and why.
    let (st, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["collecting"], false);
    assert!(v["reason"]
        .as_str()
        .unwrap()
        .contains("nothing is collected"));
    for k in ["consents", "datasets", "strategies", "evals"] {
        assert!(v[k].as_array().unwrap().is_empty(), "{k}");
    }

    // Data made by the learning engine itself (synthetic) shows up as names and counts only.
    let mut reg = jarvis_learning::Registry::new();
    reg.add("tone", 1, Box::new(|s: &str| s.to_string()));
    let l = jarvis_learning::Learning::new(core.store(), reg);
    l.consent("outcomes", true, 10).unwrap();
    l.consent("demonstration:mail", false, 11).unwrap();
    let cases = [
        jarvis_learning::Case {
            input: "SECRETWORD-in-1".into(),
            expected: "SECRETWORD-out-1".into(),
        },
        jarvis_learning::Case {
            input: "in-2".into(),
            expected: "out-2".into(),
        },
    ];
    let ds = l.add_dataset("replies", "outcomes", &cases, 12).unwrap();
    l.propose(
        "tone",
        1,
        jarvis_learning::Kind::Prompt,
        "PRIVATE-SETTING",
        "agent:x",
        13,
    )
    .unwrap();

    let (st, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(st, "OK");
    let consents = v["consents"].as_array().unwrap();
    assert_eq!(consents.len(), 2);
    assert!(consents
        .iter()
        .any(|c| c["scope"] == "outcomes" && c["granted"] == true));
    assert!(consents
        .iter()
        .any(|c| c["scope"] == "demonstration:mail" && c["granted"] == false));
    let d = &v["datasets"][0];
    assert_eq!(
        (
            d["name"].as_str(),
            d["version"].as_i64(),
            d["cases"].as_i64()
        ),
        (Some("replies"), Some(1), Some(2))
    );
    assert!(ds.sha256.starts_with(d["sha256"].as_str().unwrap()));
    let s = &v["strategies"][0];
    assert_eq!(
        (
            s["name"].as_str(),
            s["state"].as_str(),
            s["active"].as_bool()
        ),
        (Some("tone"), Some("candidate"), Some(false))
    );
    assert_eq!(s["approved_by"], serde_json::Value::Null);
    let body = v.to_string();
    assert!(
        !body.contains("SECRETWORD") && !body.contains("PRIVATE-SETTING"),
        "no cases, no settings"
    );

    drop(cl);
    drop(svc);
    core.shutdown();
}

#[test]
fn the_owner_can_allow_and_refuse_only_the_fixed_learning_scopes_and_nothing_is_collected() {
    let core = start(&tmp("consent-data"));
    let ipc = tmp("consent-ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    let granted = |v: &Value, scope: &str| {
        v["scopes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["scope"] == scope)
            .map(|s| s["granted"] == true)
    };

    // Everything is refused until the owner chooses.
    let (_, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(v["scopes"].as_array().unwrap().len(), 2);
    assert!(v["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .all(|s| s["granted"] == false && s["label"].is_string()));

    // Allow one scope, then take it back.
    let (st, v) = call(
        &mut cl,
        "learning.consent",
        &json!({"scope": "outcomes", "granted": true}),
    );
    assert_eq!(st, "OK");
    assert_eq!(granted(&v, "outcomes"), Some(true));
    assert_eq!(granted(&v, "demonstration:general"), Some(false));
    let (_, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(granted(&v, "outcomes"), Some(true));
    // The engine itself honours it: a dataset can now be stored under that scope, and not under the other.
    let l = jarvis_learning::Learning::new(core.store(), jarvis_learning::Registry::new());
    let case = [jarvis_learning::Case {
        input: "in".into(),
        expected: "out".into(),
    }];
    assert!(l.add_dataset("d", "outcomes", &case, 1).is_ok());
    assert!(l
        .add_dataset("d2", "demonstration:general", &case, 1)
        .is_err());
    let (_, v) = call(
        &mut cl,
        "learning.consent",
        &json!({"scope": "outcomes", "granted": false}),
    );
    assert_eq!(granted(&v, "outcomes"), Some(false));
    assert!(
        l.add_dataset("d3", "outcomes", &case, 2).is_err(),
        "withdrawn permission stops storing at once"
    );

    // Anything else is refused: unknown scope, scope of the engine's own form, a missing or non-boolean value.
    for p in [
        json!({"scope": "everything", "granted": true}),
        json!({"scope": "demonstration:bank", "granted": true}),
        json!({"scope": "outcomes"}),
        json!({"scope": "outcomes", "granted": "yes"}),
        json!({"granted": true}),
    ] {
        let (st, _) = call(&mut cl, "learning.consent", &p);
        assert_ne!(st, "OK", "{p}");
    }
    // A permission records a choice only: still nothing collected.
    let (_, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(v["collecting"], false);

    drop(cl);
    drop(svc);
    core.shutdown();
}

fn count(core: &Core, filter: &str) -> i64 {
    core.store()
        .read(|c| {
            c.query_row(
                &format!("SELECT COUNT(*) FROM learn_outcomes WHERE {filter}"),
                [],
                |r| r.get::<_, i64>(0),
            )
        })
        .unwrap()
}

fn add_task(core: &Core, id: &str, state: &str) {
    core.store()
        .write(|tx| {
            tx.execute("INSERT OR IGNORE INTO sessions(id, owner, created_at) VALUES ('s-out', 'owner', 1)", [])?;
            tx.execute(
                "INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES (?1, 's-out', ?2, 1, 4102444800000)",
                [id, state],
            )
        })
        .unwrap();
}

#[test]
fn outcomes_are_kept_only_after_permission_only_for_what_happens_later_and_never_any_text() {
    let core = start(&tmp("out-data"));
    let docs = tmp("out-docs");
    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    let args = json!({"path": docs});
    let outside = json!({"path": "/outside-SECRETDIR/private.txt"});

    // Before permission nothing is kept, however much happens.
    core.tool_run("fs.list", &args).unwrap();
    add_task(&core, "old-task", "DONE");
    core.learning_view().unwrap();
    assert_eq!(count(&core, "1=1"), 0);

    // Allowing it starts from now: what already happened is never read.
    core.learning_set_consent("outcomes", true).unwrap();
    assert_eq!(count(&core, "1=1"), 0, "the past is not collected");
    core.tool_run("fs.list", &args).unwrap();
    assert!(core.tool_run("fs.list", &outside).is_err());
    add_task(&core, "new-task", "DONE");
    add_task(&core, "new-task-2", "CANCELLED");
    add_task(&core, "still-running", "RUNNING");
    let v = core.learning_view().unwrap();
    assert_eq!(v["collecting"], true);
    assert_eq!(v["outcomes"]["count"], 4);
    assert_eq!(
        count(
            &core,
            "source = 'tool' AND label = 'fs.list' AND outcome = 'allowed'"
        ),
        1
    );
    assert_eq!(count(&core, "source = 'tool' AND outcome = 'refused'"), 1);
    assert_eq!(
        count(&core, "source = 'task' AND label = 'owner:interactive'"),
        2
    );
    // Collecting again adds nothing: each finished item is kept once.
    assert_eq!(core.learning_view().unwrap()["outcomes"]["count"], 4);

    // No text, path or id is in what is kept, nor in what the window can see.
    let rows: String = core
        .store()
        .read(|c| {
            c.prepare("SELECT at || label || outcome || source FROM learn_outcomes")?
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()
                .map(|v| v.join("\n"))
        })
        .unwrap();
    let docs_text = docs.to_string_lossy().into_owned();
    for body in [rows, v.to_string()] {
        for s in [
            "SECRETDIR",
            "private.txt",
            "new-task",
            "old-task",
            docs_text.as_str(),
        ] {
            assert!(!body.contains(s), "{s} is kept");
        }
    }

    // Withdrawing stops it at once; what was kept stays until the owner deletes it.
    let v = core.learning_set_consent("outcomes", false).unwrap();
    assert_eq!(v["collecting"], false);
    core.tool_run("fs.list", &args).unwrap();
    assert_eq!(count(&core, "1=1"), 4);
    // Allowing again counts from that moment, not from the time it was off.
    core.learning_set_consent("outcomes", true).unwrap();
    assert_eq!(count(&core, "1=1"), 4);
    core.tool_run("fs.list", &args).unwrap();
    assert_eq!(count(&core, "1=1"), 5);

    // Deleting removes everything and does not bring the past back.
    let v = core.learning_delete().unwrap();
    assert_eq!(v["outcomes"]["count"], 0);
    assert_eq!(v["collecting"], true);
    core.learning_view().unwrap();
    assert_eq!(count(&core, "1=1"), 0);
    core.tool_run("fs.list", &args).unwrap();
    assert_eq!(count(&core, "1=1"), 1);
    core.shutdown();
}

#[test]
fn outcomes_expire_after_ninety_days_stop_at_the_limit_and_stop_in_safe_mode() {
    let core = start(&tmp("out-limits"));
    let docs = tmp("out-limits-docs");
    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    let args = json!({"path": docs});
    core.learning_set_consent("outcomes", true).unwrap();
    let now = jarvis_contracts::now_unix_ms();

    // Older than 90 days: removed the next time anything is collected.
    core.store()
        .write(|tx| {
            tx.execute(
                "INSERT INTO learn_outcomes(at, source, label, outcome) VALUES (?1, 'tool', 'old', 'allowed')",
                [now - 91 * 86_400_000],
            )?;
            tx.execute(
                "INSERT INTO learn_outcomes(at, source, label, outcome) VALUES (?1, 'tool', 'recent', 'allowed')",
                [now - 89 * 86_400_000],
            )
        })
        .unwrap();
    core.learning_view().unwrap();
    assert_eq!(count(&core, "label = 'old'"), 0);
    assert_eq!(count(&core, "label = 'recent'"), 1);

    // At the limit nothing more is added.
    core.store()
        .write(|tx| {
            tx.execute(
                "INSERT INTO learn_outcomes(at, source, label, outcome)
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 9999)
                 SELECT ?1, 'tool', 'fill', 'allowed' FROM n",
                [now],
            )
        })
        .unwrap();
    assert_eq!(count(&core, "1=1"), 10_000);
    core.tool_run("fs.list", &args).unwrap();
    assert_eq!(count(&core, "1=1"), 10_000);
    core.learning_delete().unwrap();

    // Safe mode collects nothing, and what happened meanwhile is collected once it ends.
    core.emergency_trip("test").unwrap();
    core.learning_view().unwrap();
    assert_eq!(count(&core, "1=1"), 0);
    core.shutdown();
}

#[test]
fn the_window_can_delete_what_was_collected_over_the_socket() {
    let core = start(&tmp("out-ipc-data"));
    let ipc = tmp("out-ipc");
    let svc = core.serve_ipc(&ipc, "owner").unwrap();
    let mut cl = Client::connect(&ipc, "owner").unwrap();
    call(
        &mut cl,
        "learning.consent",
        &json!({"scope": "outcomes", "granted": true}),
    );
    core.store()
        .write(|tx| {
            tx.execute(
                "INSERT INTO learn_outcomes(at, source, label, outcome) VALUES (?1, 'tool', 'x', 'allowed')",
                [jarvis_contracts::now_unix_ms()],
            )
        })
        .unwrap();
    let (_, v) = call(&mut cl, "get.learning", &json!({}));
    assert_eq!(v["outcomes"]["count"], 1);
    let (st, v) = call(&mut cl, "learning.delete", &json!({}));
    assert_eq!(st, "OK");
    assert_eq!(v["outcomes"]["count"], 0);
    drop(cl);
    drop(svc);
    core.shutdown();
}

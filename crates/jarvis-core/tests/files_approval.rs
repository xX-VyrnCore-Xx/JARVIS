//! Writing files for the owner (ADR-035): a request puts the exact change in front of the owner, and
//! only the owner's grant makes it happen, once, exactly as shown. Real core, synthetic folders.

use jarvis_core::approvals::Decided;
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jfa-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn start(data: &Path, docs: Option<&Path>) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    if let Some(d) = docs {
        core.attach_tools(&[d.to_path_buf()]).unwrap();
    }
    core
}

fn approval_of(v: &Value) -> String {
    v["approval"].as_str().expect("an approval id").to_string()
}

fn audit(core: &Core) -> Vec<(String, String)> {
    core.tool_audit_view(50).unwrap()["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["tool"].as_str().unwrap().into(),
                r["outcome"].as_str().unwrap().into(),
            )
        })
        .collect()
}

fn staged(data: &Path) -> usize {
    std::fs::read_dir(data.join("staging")).map_or(0, |d| d.count())
}

#[test]
fn nothing_is_written_without_folders_or_for_a_locked_or_outside_path() {
    let (data, docs, other) = (tmp("a-data"), tmp("a-docs"), tmp("a-other"));
    let off = start(&tmp("a-off"), None);
    assert!(off
        .file_request(&json!({"op": "create", "path": docs.join("x.txt"), "content": "x"}))
        .is_err());
    let core = start(&data, Some(&docs));
    for bad in [
        json!({"op": "create", "path": other.join("x.txt"), "content": "x"}),
        json!({"op": "create", "path": docs.join(".env"), "content": "x"}),
        json!({"op": "create", "path": format!("{}/../x.txt", docs.display()), "content": "x"}),
        json!({"op": "create", "path": docs.join("big.txt"), "content": "x".repeat(1_048_577)}),
        json!({"op": "write", "path": docs.join("missing.txt"), "content": "x"}),
        json!({"op": "teleport", "path": docs.join("x.txt")}),
        json!({"op": "create", "path": docs.join("x.txt")}),
        json!({"op": "create", "path": docs.join("a".repeat(300)), "content": "x"}),
    ] {
        assert!(core.file_request(&bad).is_err(), "{bad}");
    }
    assert!(
        core.pending_approvals().unwrap().is_empty(),
        "a refused request asks nothing of the owner"
    );
    assert_eq!(staged(&data), 0);
    assert_eq!(std::fs::read_dir(&docs).unwrap().count(), 0);
}

#[test]
fn a_create_waits_for_the_owner_and_happens_once_exactly_as_shown() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    let core = start(&data, Some(&docs));
    let f = docs.join("nuovo.txt");
    let v = core
        .file_request(&json!({"op": "create", "path": f, "content": "ciao"}))
        .unwrap();
    assert!(!f.exists(), "nothing happens before the owner decides");
    let pending = core.pending_approvals().unwrap();
    assert_eq!(pending.len(), 1);
    assert!(
        pending[0].summary.contains("nuovo.txt") && pending[0].summary.contains("4 bytes"),
        "{}",
        pending[0].summary
    );
    assert_eq!(staged(&data), 1);
    let id = approval_of(&v);
    assert_eq!(
        core.decide_approval(&id, true).unwrap(),
        Decided::Executed { output_len: 0 }
    );
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "ciao");
    assert_eq!(staged(&data), 0, "the staged copy is removed");
    assert!(
        core.decide_approval(&id, true).is_err(),
        "an approval is used once"
    );
    assert!(audit(&core).contains(&("fs.create".into(), "allowed".into())));
}

#[test]
fn a_denial_changes_nothing_and_cleans_up() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let core = start(&data, Some(&docs));
    let f = docs.join("no.txt");
    let id = approval_of(
        &core
            .file_request(&json!({"op": "create", "path": f, "content": "x"}))
            .unwrap(),
    );
    assert_eq!(core.decide_approval(&id, false).unwrap(), Decided::Denied);
    assert!(!f.exists());
    assert_eq!(staged(&data), 0);
}

#[test]
fn a_write_replaces_the_content_and_keeps_the_old_version() {
    let (data, docs) = (tmp("d-data"), tmp("d-docs"));
    let core = start(&data, Some(&docs));
    let f = docs.join("a.txt");
    std::fs::write(&f, "uno").unwrap();
    let id = approval_of(
        &core
            .file_request(&json!({"op": "write", "path": f, "content": "due"}))
            .unwrap(),
    );
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        "uno",
        "not before the grant"
    );
    core.decide_approval(&id, true).unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "due");
    let kept: Vec<_> = std::fs::read_dir(data.join("trash"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(std::fs::read_to_string(&kept[0]).unwrap(), "uno");
    assert!(audit(&core).contains(&("fs.write".into(), "allowed".into())));
}

#[test]
fn content_changed_after_the_request_is_not_written() {
    let (data, docs) = (tmp("e-data"), tmp("e-docs"));
    let core = start(&data, Some(&docs));
    let f = docs.join("x.txt");
    let id = approval_of(
        &core
            .file_request(&json!({"op": "create", "path": f, "content": "come mostrato"}))
            .unwrap(),
    );
    let stage = std::fs::read_dir(data.join("staging"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    std::fs::write(&stage, "diverso da quello approvato").unwrap();
    assert_eq!(core.decide_approval(&id, true).unwrap(), Decided::Failed);
    assert!(!f.exists());
    assert!(audit(&core).contains(&("fs.create".into(), "failed".into())));
}

#[test]
fn a_move_happens_only_after_the_grant_and_never_replaces() {
    let (data, docs) = (tmp("f-data"), tmp("f-docs"));
    let core = start(&data, Some(&docs));
    std::fs::write(docs.join("a.txt"), "uno").unwrap();
    std::fs::write(docs.join("b.txt"), "due").unwrap();
    let id = approval_of(
        &core
            .file_request(
                &json!({"op": "move", "path": docs.join("a.txt"), "to": docs.join("c.txt")}),
            )
            .unwrap(),
    );
    assert!(docs.join("a.txt").exists());
    core.decide_approval(&id, true).unwrap();
    assert!(!docs.join("a.txt").exists() && docs.join("c.txt").exists());
    // A destination that exists is refused when the request is made, before the owner is asked.
    assert!(core
        .file_request(&json!({"op": "move", "path": docs.join("b.txt"), "to": docs.join("c.txt")}))
        .is_err());
    assert!(audit(&core).contains(&("fs.move".into(), "allowed".into())));
}

#[cfg(unix)]
#[test]
fn a_folder_swapped_for_a_link_between_request_and_grant_is_not_written_through() {
    let (data, docs, other) = (tmp("g-data"), tmp("g-docs"), tmp("g-other"));
    let core = start(&data, Some(&docs));
    std::fs::create_dir(docs.join("sub")).unwrap();
    let id = approval_of(
        &core
            .file_request(&json!({"op": "create", "path": docs.join("sub/x.txt"), "content": "x"}))
            .unwrap(),
    );
    std::fs::remove_dir(docs.join("sub")).unwrap();
    std::os::unix::fs::symlink(&other, docs.join("sub")).unwrap();
    assert_eq!(core.decide_approval(&id, true).unwrap(), Decided::Failed);
    assert!(!other.join("x.txt").exists());
}

#[test]
fn a_delete_asks_first_and_only_ever_goes_to_the_recycle_bin() {
    let (data, docs) = (tmp("h-data"), tmp("h-docs"));
    let core = start(&data, Some(&docs));
    let f = docs.join("vecchio.txt");
    std::fs::write(&f, "da cestinare").unwrap();
    // Too big or too many items: refused before the owner is asked.
    std::fs::create_dir(docs.join("troppi")).unwrap();
    for i in 0..1001 {
        std::fs::write(docs.join(format!("troppi/{i}.txt")), "").unwrap();
    }
    assert!(core
        .file_request(&json!({"op": "delete", "path": docs.join("troppi")}))
        .is_err());
    assert!(
        core.file_request(&json!({"op": "delete", "path": docs}))
            .is_err(),
        "the allowed folder itself"
    );
    assert!(core.pending_approvals().unwrap().is_empty());

    let v = core
        .file_request(&json!({"op": "delete", "path": f}))
        .unwrap();
    assert!(f.exists(), "nothing happens before the owner decides");
    let summary = core.pending_approvals().unwrap()[0].summary.clone();
    assert!(
        summary.contains("Recycle Bin") && summary.contains("vecchio.txt"),
        "{summary}"
    );
    let outcome = core.decide_approval(&approval_of(&v), true).unwrap();
    if cfg!(windows) {
        assert_eq!(outcome, Decided::Executed { output_len: 0 });
        assert!(!f.exists());
        assert!(audit(&core).contains(&("fs.delete".into(), "allowed".into())));
    } else {
        // No Recycle Bin here: the delete fails closed and the file stays.
        assert_eq!(outcome, Decided::Failed);
        assert!(f.exists());
        assert!(audit(&core).contains(&("fs.delete".into(), "failed".into())));
    }
}

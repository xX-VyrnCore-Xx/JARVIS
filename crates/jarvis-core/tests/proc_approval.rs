//! Running programs for the owner (ADR-036): a request shows the exact command, and only the owner's
//! grant starts it, once. Real core, synthetic folders. Linux proves the gate and that nothing starts
//! there; the Windows job proves the real run in the AppContainer.

use jarvis_core::approvals::Decided;
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jpa-{}-{tag}", std::process::id()));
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

/// A request for a harmless command in `docs`: `cmd /c echo hello` on Windows, a script elsewhere.
fn echo(docs: &Path) -> Value {
    if cfg!(windows) {
        json!({"program": "cmd", "args": ["/c", "echo hello"], "cwd": docs})
    } else {
        let p = docs.join("tool.sh");
        std::fs::write(&p, "#!/bin/sh\necho hello\n").unwrap();
        json!({"program": p, "args": ["hello"], "cwd": docs})
    }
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

#[test]
fn nothing_is_asked_when_the_tools_are_off_or_the_command_is_refused() {
    let (data, docs, other) = (tmp("a-data"), tmp("a-docs"), tmp("a-other"));
    let off = start(&tmp("a-off"), None);
    assert!(
        off.proc_request(&echo(&docs)).is_err(),
        "no folders, no commands"
    );
    let core = start(&data, Some(&docs));
    for bad in [
        json!({"program": "format", "args": ["c:"], "cwd": docs}),
        json!({"program": "cmd", "args": ["/c", "net user x"], "cwd": docs}),
        json!({"program": "powershell", "args": ["-enc", "AAAA"], "cwd": docs}),
        json!({"program": "tool", "cwd": other}),
        json!({"program": "tool", "cwd": format!("{}/../", docs.display())}),
        json!({"program": "tool", "cwd": docs, "timeout_s": 500}),
        json!({"program": "tool", "cwd": docs, "args": "ls"}),
        json!({"program": "tool"}),
        json!({"program": "tool", "cwd": docs, "args": ["x".repeat(900)]}),
    ] {
        assert!(core.proc_request(&bad).is_err(), "{bad}");
    }
    assert!(core.pending_approvals().unwrap().is_empty());
    assert!(!data.join("runs").exists());
}

#[test]
fn a_folder_with_a_secret_in_it_is_not_a_place_to_run_commands() {
    let (data, docs) = (tmp("s-data"), tmp("s-docs"));
    std::fs::create_dir_all(docs.join("a")).unwrap();
    std::fs::write(docs.join("a/.env"), "KEY=1").unwrap();
    let core = start(&data, Some(&docs));
    assert!(core.proc_request(&echo(&docs)).is_err());
    assert!(core.pending_approvals().unwrap().is_empty());
}

#[test]
fn the_owner_sees_the_whole_command_and_nothing_starts_before_the_grant() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    let core = start(&data, Some(&docs));
    let r = core.proc_request(&echo(&docs)).unwrap();
    let summary = r["summary"].as_str().unwrap();
    assert!(summary.contains("hello"), "{summary}");
    assert!(summary.contains("Network off"));
    assert!(summary.contains("not change it"));
    assert_eq!(core.pending_approvals().unwrap().len(), 1);
    assert!(
        core.proc_result(r["approval"].as_str().unwrap()).is_err(),
        "no result before the grant"
    );
    assert!(!data.join("runs").exists());
}

#[test]
fn a_denial_starts_nothing_and_a_grant_works_once() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let core = start(&data, Some(&docs));
    let id = core.proc_request(&echo(&docs)).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(core.decide_approval(&id, false).unwrap(), Decided::Denied);
    assert!(core.proc_result(&id).is_err());
    assert!(audit(&core).iter().all(|(t, _)| t != "shell.run"));

    let id = core.proc_request(&echo(&docs)).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    let outcome = core.decide_approval(&id, true).unwrap();
    let result = core.proc_result(&id).unwrap();
    assert_eq!(result["untrusted"], json!(true));
    if cfg!(windows) {
        assert!(matches!(outcome, Decided::Executed { .. }), "{result}");
        assert_eq!(result["status"], json!(0), "{result}");
        assert!(result["stdout"].as_str().unwrap().contains("hello"));
        assert!(
            !std::fs::read_dir(data.join("runs")).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("tmp-")),
            "the private TEMP is gone"
        );
        assert!(audit(&core).contains(&("shell.run".into(), "allowed".into())));
    } else {
        assert_eq!(outcome, Decided::Failed, "nothing may start on Linux");
        assert_eq!(result["state"], json!("failed"), "{result}");
        assert!(audit(&core).contains(&("shell.run".into(), "failed".into())));
    }
    assert!(core.decide_approval(&id, true).is_err(), "single use");
}

#[test]
fn the_audit_keeps_the_command_but_never_the_output() {
    let (data, docs) = (tmp("d-data"), tmp("d-docs"));
    let core = start(&data, Some(&docs));
    let id = core.proc_request(&echo(&docs)).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    let _ = core.decide_approval(&id, true);
    let text = core.tool_audit_view(50).unwrap().to_string();
    assert!(text.contains("shell.run"));
    if cfg!(windows) {
        // `hello` is in the command text too; the output is a separate line that would show twice.
        assert!(!text.contains("hello\\r\\n"), "{text}");
    }
}

#[test]
fn a_result_is_only_read_by_a_plain_approval_id() {
    let (data, docs) = (tmp("e-data"), tmp("e-docs"));
    let core = start(&data, Some(&docs));
    for bad in ["", "../x", "a/b", "a\\b", "x.json", &"a".repeat(65)] {
        assert!(core.proc_result(bad).is_err(), "{bad}");
    }
}

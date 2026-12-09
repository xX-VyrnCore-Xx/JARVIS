//! Which folders the files tool may touch (ADR-035): the owner adds one through an approval, it is
//! remembered across restarts, and some places can never be added. Real core, synthetic folders.

use jarvis_core::approvals::Decided;
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jff-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

fn id_of(v: &Value) -> String {
    v["approval"].as_str().unwrap().to_string()
}

#[test]
fn a_folder_is_added_only_after_the_owner_approves_and_is_remembered() {
    let (data, docs) = (tmp("a-data"), tmp("a-docs"));
    let core = start(&data);
    assert_eq!(core.tools_status().unwrap()["enabled"], false);
    let v = core.folder_request(docs.to_str().unwrap()).unwrap();
    assert_eq!(
        core.tools_status().unwrap()["enabled"],
        false,
        "nothing before the owner decides"
    );
    let summary = core.pending_approvals().unwrap()[0].summary.clone();
    assert!(
        summary.contains(docs.file_name().unwrap().to_str().unwrap()),
        "{summary}"
    );
    assert_eq!(
        core.decide_approval(&id_of(&v), true).unwrap(),
        Decided::Executed { output_len: 0 }
    );
    let st = core.tools_status().unwrap();
    assert_eq!(st["enabled"], true);
    assert_eq!(st["owner_folders"], json!([docs.display().to_string()]));
    core.shutdown();

    // After a restart the folder is still allowed, with no folder in the configuration.
    let again = start(&data);
    assert_eq!(
        again.tools_status().unwrap()["enabled"],
        false,
        "attached by the daemon, not by start"
    );
    again.attach_tools(&[]).unwrap();
    assert_eq!(
        again.tools_status().unwrap()["owner_folders"],
        json!([docs.display().to_string()])
    );
    // The folder works: a request inside it is accepted, one outside is not.
    assert!(again
        .file_request(&json!({"op": "create", "path": docs.join("x.txt"), "content": "x"}))
        .is_ok());
    assert!(again
        .file_request(&json!({"op": "create", "path": tmp("a-out").join("x.txt"), "content": "x"}))
        .is_err());
}

#[test]
fn a_denied_folder_is_not_added() {
    let (data, docs) = (tmp("b-data"), tmp("b-docs"));
    let core = start(&data);
    let v = core.folder_request(docs.to_str().unwrap()).unwrap();
    assert_eq!(
        core.decide_approval(&id_of(&v), false).unwrap(),
        Decided::Denied
    );
    assert_eq!(core.tools_status().unwrap()["enabled"], false);
}

#[test]
fn some_places_can_never_be_added() {
    let (data, docs) = (tmp("c-data"), tmp("c-docs"));
    let core = start(&data);
    std::fs::write(docs.join("file.txt"), "x").unwrap();
    let inside_data = data.join("nested");
    std::fs::create_dir_all(&inside_data).unwrap();
    let mut bad: Vec<String> = vec![
        "relative/folder".into(),
        docs.join("missing").display().to_string(),
        docs.join("file.txt").display().to_string(),
        data.display().to_string(),
        inside_data.display().to_string(),
        data.parent().unwrap().display().to_string(),
        format!(
            "{}/../{}",
            docs.display(),
            docs.file_name().unwrap().to_str().unwrap()
        ),
    ];
    #[cfg(unix)]
    bad.push("/".into());
    #[cfg(windows)]
    bad.push("C:\\".into());
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        bad.push(PathBuf::from(home).display().to_string());
    }
    for b in bad {
        assert!(core.folder_request(&b).is_err(), "{b}");
    }
    assert!(core.pending_approvals().unwrap().is_empty());
}

#[test]
fn the_owner_can_take_a_folder_away_without_asking_but_not_one_from_the_configuration() {
    let (data, docs, cfg) = (tmp("d-data"), tmp("d-docs"), tmp("d-cfg"));
    let core = start(&data);
    core.attach_tools(std::slice::from_ref(&cfg)).unwrap();
    let id = id_of(&core.folder_request(docs.to_str().unwrap()).unwrap());
    core.decide_approval(&id, true).unwrap();
    assert_eq!(
        core.tools_status().unwrap()["folders"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        core.folder_remove(cfg.to_str().unwrap()).is_err(),
        "a folder from the configuration is changed there"
    );
    core.folder_remove(docs.to_str().unwrap()).unwrap();
    let st = core.tools_status().unwrap();
    assert_eq!(st["owner_folders"], json!([]));
    assert_eq!(st["folders"], json!([cfg.display().to_string()]));
    assert!(core
        .file_request(&json!({"op": "create", "path": docs.join("x.txt"), "content": "x"}))
        .is_err());
}

#[test]
fn results_reach_the_cloud_model_only_from_a_folder_the_owner_switched_on_by_approval() {
    let (data, docs, other) = (tmp("e-data"), tmp("e-docs"), tmp("e-other"));
    std::fs::create_dir_all(docs.join("sub")).unwrap();
    let core = start(&data);
    core.attach_tools(std::slice::from_ref(&docs)).unwrap();
    let inside = docs.join("sub").join("a.txt");
    assert!(!core.cloud_ok(inside.to_str().unwrap()), "off by default");
    // Not an allowed folder: refused, nothing asked.
    assert!(core.folder_cloud(other.to_str().unwrap(), true).is_err());
    assert!(core.pending_approvals().unwrap().is_empty());
    // Asking changes nothing until the owner grants; a denial leaves it off.
    let v = core.folder_cloud(docs.to_str().unwrap(), true).unwrap();
    assert!(!core.cloud_ok(inside.to_str().unwrap()));
    assert_eq!(
        core.decide_approval(&id_of(&v), false).unwrap(),
        Decided::Denied
    );
    assert!(!core.cloud_ok(inside.to_str().unwrap()));
    let v = core.folder_cloud(docs.to_str().unwrap(), true).unwrap();
    assert!(v["summary"].as_str().unwrap().contains("cloud"));
    core.decide_approval(&id_of(&v), true).unwrap();
    assert!(core.cloud_ok(inside.to_str().unwrap()));
    assert!(core.cloud_ok(docs.to_str().unwrap()));
    assert!(
        !core.cloud_ok(other.join("x.txt").to_str().unwrap()),
        "only inside that folder"
    );
    assert!(
        !core.cloud_ok(&format!("{}/../x.txt", docs.display())),
        "no escape by .."
    );
    assert_eq!(
        core.tools_status().unwrap()["cloud_folders"],
        json!([docs.display().to_string()])
    );
    // Switching off needs no approval and takes effect at once.
    core.folder_cloud(docs.to_str().unwrap(), false).unwrap();
    assert!(!core.cloud_ok(inside.to_str().unwrap()));
    assert_eq!(core.tools_status().unwrap()["cloud_folders"], json!([]));
}

#[test]
fn the_cloud_switch_is_remembered_and_dies_with_the_folder() {
    let (data, docs) = (tmp("f-data"), tmp("f-docs"));
    {
        let core = start(&data);
        let id = id_of(&core.folder_request(docs.to_str().unwrap()).unwrap());
        core.decide_approval(&id, true).unwrap();
        let id = id_of(&core.folder_cloud(docs.to_str().unwrap(), true).unwrap());
        core.decide_approval(&id, true).unwrap();
        core.shutdown();
    }
    let core = start(&data);
    core.attach_tools(&[]).unwrap();
    assert!(
        core.cloud_ok(docs.join("a.txt").to_str().unwrap()),
        "kept across a restart"
    );
    core.folder_remove(docs.to_str().unwrap()).unwrap();
    assert!(
        !core.cloud_ok(docs.join("a.txt").to_str().unwrap()),
        "removing the folder removes the switch"
    );
}

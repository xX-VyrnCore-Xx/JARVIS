//! What the owner can clear from the Control Center (ADR-047): fixed folders only, sizes shown first, a download
//! in progress is never touched, and an unknown item is refused. Synthetic files only.

use jarvis_core::models::{Fetch, Models};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jst-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

struct Never;
impl Fetch for Never {
    fn get(&self, _: &str, _: &Path, _: u64, _: &dyn Fn(u64)) -> Result<u64, String> {
        Err("no network in this test".into())
    }
}

fn start(dir: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(dir, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

fn size_of(view: &serde_json::Value, id: &str) -> u64 {
    view["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id)
        .unwrap()["bytes"]
        .as_u64()
        .unwrap()
}

#[test]
fn only_the_fixed_items_can_be_cleared_and_the_sizes_are_shown_first() {
    let data = tmp("data");
    let core = start(&data);
    let models_dir = tmp("models");
    core.attach_models(Models::new(&models_dir, Arc::new(Never)));
    std::fs::create_dir_all(data.join("trash")).unwrap();
    std::fs::write(data.join("trash/old.txt"), vec![1u8; 2_000]).unwrap();
    std::fs::create_dir_all(data.join("runs")).unwrap();
    std::fs::write(data.join("runs/out.txt"), vec![1u8; 300]).unwrap();
    std::fs::create_dir_all(models_dir.join("voice-it-paola")).unwrap();
    std::fs::write(
        models_dir.join("voice-it-paola/model.onnx.part"),
        vec![1u8; 700],
    )
    .unwrap();
    // A finished voice file next to it is not a leftover.
    std::fs::write(models_dir.join("voice-it-paola/keep.json"), b"{}").unwrap();

    let v = core.storage_view();
    assert_eq!(size_of(&v, "old_versions"), 2_000);
    assert_eq!(size_of(&v, "run_results"), 300);
    assert_eq!(size_of(&v, "downloads"), 700);
    assert!(v["data_bytes"].as_u64().unwrap() >= 2_300);

    assert_eq!(core.storage_clear("old_versions").unwrap()["freed"], 2_000);
    assert_eq!(core.storage_clear("downloads").unwrap()["freed"], 700);
    assert!(
        models_dir.join("voice-it-paola/keep.json").exists(),
        "a finished file stays"
    );
    assert!(!models_dir.join("voice-it-paola/model.onnx.part").exists());
    assert_eq!(size_of(&core.storage_view(), "old_versions"), 0);
    assert_eq!(
        size_of(&core.storage_view(), "run_results"),
        300,
        "the other items are untouched"
    );

    for bad in ["", "jarvis.db", "../trash", "models", "core.log"] {
        assert!(core.storage_clear(bad).is_err(), "{bad:?}");
    }
    assert!(data.join("jarvis.db").exists());
}

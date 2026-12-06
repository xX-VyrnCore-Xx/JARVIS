//! The experimental wake word (ADR-025): the core starts the helper only while the owner has the wake
//! word on, turns what it says into a conversation turn, and stops it when switched off. The helper here
//! is a shell script that prints one `HEARD` line and then waits; the real one needs a microphone.
#![cfg(unix)]

use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jwk-{}-{tag}", std::process::id()));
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

fn wait(secs: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(secs) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

fn voice_messages(core: &Core) -> Vec<(String, String)> {
    let Some(p) = core
        .list_projects()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Voice")
        .and_then(|p| p["id"].as_str().map(str::to_string))
    else {
        return vec![];
    };
    let v = core.project_view(&p).unwrap();
    v["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["messages"].as_array().unwrap().iter())
        .map(|m| {
            (
                m["role"].as_str().unwrap().to_string(),
                m["body"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

#[test]
fn the_helper_runs_only_while_the_wake_word_is_on_and_what_it_hears_becomes_a_turn() {
    let dir = tmp("wake");
    let marker = dir.join("started");
    let script = dir.join("helper.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho started >> {m}\nprintf 'garbage line\\nHEARD what time is it\\n'\nsleep 600\n",
            m = marker.display()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let core = start(&dir.join("d"));
    let _guard = core.run_wake(script.clone());

    // Off by default: nothing is started and nothing is recorded.
    std::thread::sleep(Duration::from_millis(900));
    assert!(
        !marker.exists(),
        "the helper must not run while the wake word is off"
    );
    assert!(voice_messages(&core).is_empty());

    // Switched on: the helper starts and its line is answered (the default answerer says no model).
    core.set_voice_settings(Some(true), None).unwrap();
    assert!(wait(10, || marker.exists()), "the helper must start");
    assert!(
        wait(10, || voice_messages(&core).len() >= 2),
        "a turn and its answer: {:?}",
        voice_messages(&core)
    );
    let m = voice_messages(&core);
    assert_eq!(
        (m[0].0.as_str(), m[0].1.as_str()),
        ("user", "what time is it")
    );
    assert_eq!(m[1].0, "assistant");
    assert_eq!(m.len(), 2, "the garbage line is ignored: {m:?}");

    // Switched off again: the helper is stopped (a second switch-on starts it once more).
    core.set_voice_settings(Some(false), None).unwrap();
    std::thread::sleep(Duration::from_millis(900));
    core.set_voice_settings(Some(true), None).unwrap();
    assert!(
        wait(10, || std::fs::read_to_string(&marker)
            .map(|t| t.lines().count() >= 2)
            .unwrap_or(false)),
        "it starts again after being switched off"
    );
    drop(_guard);
    core.shutdown();
}

#[test]
fn the_wake_word_never_answers_what_the_microphone_hears_while_jarvis_speaks() {
    let dir = tmp("echo");
    let script = dir.join("helper.sh");
    std::fs::write(
        &script,
        "#!/bin/sh\nprintf 'HEARD it is me talking\\n'\nsleep 600\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let core = start(&dir.join("d"));
    core.set_speaking(true); // JARVIS is talking when the helper's line arrives
    let _guard = core.run_wake(script);
    core.set_voice_settings(Some(true), None).unwrap();
    std::thread::sleep(Duration::from_millis(2_000));
    assert!(
        voice_messages(&core).is_empty(),
        "heard while speaking is its own echo: {:?}",
        voice_messages(&core)
    );
    drop(_guard);
    core.shutdown();
}

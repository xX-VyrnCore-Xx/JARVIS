//! A core started by the desktop app must not outlive it (`jarvisd --exit-with-parent`), however the app
//! ends. The "app" here is a shell that starts the daemon and then exits.
#![cfg(unix)] // `--exit-with-parent` has no Windows implementation yet (see docs/06-platforms/WINDOWS.md)

use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    // Short: a Unix socket path is limited to about 100 characters.
    let d = PathBuf::from(format!("/tmp/jpar-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn alive(pid: &str) -> bool {
    Command::new("/bin/kill")
        .args(["-0", pid])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Start the daemon from a shell that exits after a second; return the daemon's pid.
fn daemon_under_a_short_lived_parent(tag: &str, flag: &str) -> String {
    let d = tmp(tag);
    let script = format!(
        "{} --data {}/d --ipc {}/i --worker {} --no-notify {} >/dev/null 2>&1 & echo $!; sleep 1.5",
        env!("CARGO_BIN_EXE_jarvisd"),
        d.display(),
        d.display(),
        env!("CARGO_BIN_EXE_jarvis-worker"),
        flag
    );
    let out = Command::new("/bin/sh")
        .args(["-c", &script])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn a_core_started_with_the_flag_stops_when_its_parent_is_gone() {
    let pid = daemon_under_a_short_lived_parent("flag", "--exit-with-parent");
    assert!(!pid.is_empty());
    let t = Instant::now();
    while alive(&pid) && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive(&pid), "the core outlived its parent");
}

#[test]
fn without_the_flag_the_core_keeps_running_as_a_launchd_agent_would() {
    let pid = daemon_under_a_short_lived_parent("noflag", "");
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        alive(&pid),
        "a core without the flag is not tied to its parent"
    );
    let _ = Command::new("/bin/kill").args(["-TERM", &pid]).status();
    let t = Instant::now();
    while alive(&pid) && t.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive(&pid));
}

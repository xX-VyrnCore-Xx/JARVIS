#![cfg(unix)]
//! The core's side of the runner against the real binary (unsandboxed here; the sandbox is proven by the
//! macOS job). ADR-042.

use jarvis_runner::client::run_via;
use jarvis_runner::stream::Limits;
use jarvis_runner::{user_process_count, Job};
use std::fs;
use std::path::Path;

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!(
        "jarvis-runner-client-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn job(args: &[&str], write: bool) -> Job {
    Job {
        program: "/bin/sh".into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        timeout_s: 10,
        write,
        max_procs: user_process_count().unwrap() + 64,
    }
}

/// The unsandboxed runner binary stands in here; its sandbox is checked by the macOS job.
fn with_home() -> &'static Path {
    let h = std::env::temp_dir().join(format!("jarvis-runner-home-{}", std::process::id()));
    fs::create_dir_all(&h).unwrap();
    std::env::set_var("HOME", &h);
    Box::leak(Box::new(h))
}

const RUNNER: &str = env!("CARGO_BIN_EXE_jarvis-runner");

#[test]
fn an_approved_write_changes_the_real_folder_and_a_read_only_run_does_not() {
    with_home();
    let d = dir("rw");
    fs::write(d.join("a.txt"), b"one").unwrap();
    let ro = run_via(
        Path::new(RUNNER),
        &d,
        &job(&["-c", "echo two > a.txt; echo n > new.txt"], false),
        &Limits::default(),
        &|_| true,
    )
    .unwrap();
    assert_eq!(ro.outcome.status, Some(0));
    assert_eq!(ro.applied, 0);
    assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"one");
    assert!(!d.join("new.txt").exists());
    let rw = run_via(
        Path::new(RUNNER),
        &d,
        &job(&["-c", "echo two > a.txt; echo n > new.txt"], true),
        &Limits::default(),
        &|_| true,
    )
    .unwrap();
    assert_eq!(rw.applied, 2);
    assert_eq!(fs::read(d.join("a.txt")).unwrap(), b"two\n");
    assert_eq!(fs::read(d.join("new.txt")).unwrap(), b"n\n");
}

#[test]
fn a_folder_with_a_link_or_a_missing_runner_means_nothing_runs() {
    with_home();
    let d = dir("link");
    std::os::unix::fs::symlink("/etc/hosts", d.join("l")).unwrap();
    let r = run_via(
        Path::new(RUNNER),
        &d,
        &job(&["-c", "true"], false),
        &Limits::default(),
        &|_| true,
    );
    assert!(r.unwrap_err().contains("cannot be copied"));
    let d2 = dir("norunner");
    let r = run_via(
        Path::new("/nonexistent/jarvis-runner"),
        &d2,
        &job(&["-c", "true"], false),
        &Limits::default(),
        &|_| true,
    );
    assert!(r.unwrap_err().contains("could not be started"));
}

#[test]
fn a_locked_name_among_the_changes_stops_all_of_them() {
    with_home();
    let d = dir("locked");
    let r = run_via(
        Path::new(RUNNER),
        &d,
        &job(&["-c", "echo a > ok.txt; echo k > .env"], true),
        &Limits::default(),
        &|n| n != ".env",
    );
    assert!(r.unwrap_err().contains("locked"));
    assert!(!d.join("ok.txt").exists(), "all or nothing");
}

#[test]
fn a_refused_job_is_an_error_with_the_reason() {
    with_home();
    let d = dir("refused");
    let mut j = job(&["-c", "true"], false);
    j.program = "/tmp/evil".into();
    let r = run_via(Path::new(RUNNER), &d, &j, &Limits::default(), &|_| true);
    assert!(r.unwrap_err().contains("not in a system folder"));
}

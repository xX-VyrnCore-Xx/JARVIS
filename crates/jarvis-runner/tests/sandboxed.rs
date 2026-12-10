//! The real runner inside the App Sandbox (ADR-042). macOS only: it signs a copy of the built runner as
//! a nested app with only the sandbox entitlement, exactly as the release does, and checks what a job
//! can and cannot do. Where the sandbox is not enforced (a failure here) nothing about isolation is
//! claimed.
#![cfg(target_os = "macos")]

use jarvis_runner::protocol::{read_outcome, write_job};
use jarvis_runner::stream::{read_entries, write_end, write_entry, Entry, Kind, Limits};
use jarvis_runner::{user_process_count, Job, Outcome};
use std::io::Write;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ENTITLEMENTS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>com.apple.security.app-sandbox</key><true/></dict></plist>
"#;
const INFO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.jarvis.runner.citest</string>
<key>CFBundleExecutable</key><string>jarvis-runner</string>
<key>CFBundleName</key><string>JarvisRunner</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>
"#;

static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn sandboxed_runner() -> PathBuf {
    // One app per call: the two tests run side by side and must not remove each other's copy.
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let app = std::env::temp_dir().join(format!("JarvisRunnerCi-{}-{n}.app", std::process::id()));
    let _ = std::fs::remove_dir_all(&app);
    let macos = app.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).unwrap();
    std::fs::write(app.join("Contents/Info.plist"), INFO).unwrap();
    let bin = macos.join("jarvis-runner");
    std::fs::copy(env!("CARGO_BIN_EXE_jarvis-runner"), &bin).unwrap();
    let ent = std::env::temp_dir().join(format!("runner-{}-{n}.entitlements", std::process::id()));
    std::fs::write(&ent, ENTITLEMENTS).unwrap();
    let ok = Command::new("codesign")
        .args(["--force", "--sign", "-", "--entitlements"])
        .arg(&ent)
        .arg(&app)
        .status()
        .unwrap()
        .success();
    assert!(ok, "codesign failed");
    bin
}

fn run(bin: &Path, job: &Job, entries: &[Entry]) -> (Outcome, Vec<Entry>) {
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut si = child.stdin.take().unwrap();
        write_job(&mut si, job).unwrap();
        for e in entries {
            write_entry(&mut si, e).unwrap();
        }
        write_end(&mut si).unwrap();
        si.flush().unwrap();
    }
    let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
    let o = read_outcome(&mut out).expect("the sandboxed runner did not answer");
    let ch = read_entries(&mut out, &Limits::default()).unwrap_or_default();
    let _ = child.wait();
    (o, ch)
}

fn sh(script: &str, write: bool) -> Job {
    Job {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        timeout_s: 20,
        write,
        max_procs: user_process_count().unwrap() + 64,
    }
}

fn file(p: &str, d: &[u8]) -> Entry {
    Entry {
        path: p.into(),
        kind: Kind::File,
        mode: 0o644,
        data: d.to_vec(),
    }
}

#[test]
fn the_runner_in_the_sandbox_works_on_the_copy_and_cannot_touch_anything_else() {
    let bin = sandboxed_runner();
    let outside =
        std::env::temp_dir().join(format!("jarvis-runner-outside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), b"owner secret").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    // Works: a system program reads the copy, and a write comes back as a change.
    let (o, ch) = run(
        &bin,
        &sh("cat a.txt; echo new > b.txt", true),
        &[file("a.txt", b"hello")],
    );
    assert!(o.refused.is_none(), "{o:?}");
    assert_eq!(o.status, Some(0), "{o:?}");
    assert_eq!(o.stdout, "hello");
    assert!(ch.iter().any(|e| e.path == "b.txt"), "{ch:?}");

    // Cannot read the owner's other files.
    let (o, _) = run(
        &bin,
        &sh(&format!("cat {}/secret.txt", outside.display()), false),
        &[],
    );
    assert!(
        !o.stdout.contains("owner secret"),
        "the sandbox let the program read outside: {o:?}"
    );
    assert_ne!(o.status, Some(0), "{o:?}");

    // Cannot write outside.
    let target = outside.join("written.txt");
    let (o, _) = run(
        &bin,
        &sh(&format!("echo x > {}", target.display()), true),
        &[],
    );
    assert!(
        !target.exists(),
        "the sandbox let the program write outside: {o:?}"
    );

    // Cannot reach the network (a local listener is open).
    let (o, _) = run(
        &bin,
        &sh(
            &format!("/usr/bin/curl -s -m 3 http://127.0.0.1:{port}/"),
            false,
        ),
        &[],
    );
    listener.set_nonblocking(true).unwrap();
    assert!(
        listener.accept().is_err(),
        "the program reached the network: {o:?}"
    );

    // A program of the owner's inside the copy: reported, not asserted (spike S-1d question).
    let mut exe = file("tool.sh", b"#!/bin/sh\necho ran-from-the-copy\n");
    exe.mode = 0o755;
    let job = Job {
        program: "./tool.sh".into(),
        args: vec![],
        timeout_s: 10,
        write: false,
        max_procs: user_process_count().unwrap() + 64,
    };
    let (o, _) = run(&bin, &job, &[exe]);
    println!(
        "INFO own program in the copy: status={:?} stdout={:?} stderr={:?} refused={:?}",
        o.status, o.stdout, o.stderr, o.refused
    );
}

#[test]
fn a_runner_without_the_sandbox_entitlement_is_recognised() {
    // The precheck the core will use before every run (S-1 Q5): the entitlement is read from the signature.
    let bin = sandboxed_runner();
    let show = |p: &Path| {
        let o = Command::new("codesign")
            .args(["-d", "--entitlements", "-"])
            .arg(p)
            .output()
            .unwrap();
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };
    assert!(show(&bin).contains("com.apple.security.app-sandbox"));
    assert!(!show(Path::new(env!("CARGO_BIN_EXE_jarvis-runner")))
        .contains("com.apple.security.app-sandbox"));
}

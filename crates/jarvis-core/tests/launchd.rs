//! The launchd agent (REQ-SYSTEM-CORE-001): a valid definition with the right restart policy, an
//! installer that does exactly what it says and nothing else, and no test that loads anything into the
//! user's session (that is the owner's `scripts/launchd-smoke.sh`).
#![cfg(unix)]

use jarvis_core::launchd::{
    agent_path, install, parse_status, status, uninstall, Launchctl, Service, Status,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Command;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jlch-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn svc(dir: &Path) -> Service {
    Service {
        label: "dev.jarvis.test".into(),
        program: "/opt/jarvis/jarvisd".into(),
        args: vec![
            "--data".into(),
            "/Users/me/data".into(),
            "--ipc".into(),
            "/Users/me/ipc".into(),
        ],
        log_dir: dir.join("logs"),
    }
}

/// Records every call and answers from a script.
#[derive(Default)]
struct Recorder {
    calls: RefCell<Vec<Vec<String>>>,
    fail_on: Option<&'static str>,
}

impl Launchctl for Recorder {
    fn run(&self, args: &[&str]) -> Result<String, String> {
        self.calls
            .borrow_mut()
            .push(args.iter().map(ToString::to_string).collect());
        if self.fail_on == Some(args[0]) {
            Err("Bootstrap failed: 5: Input/output error".into())
        } else {
            Ok("state = running\n\tpid = 4242\n".into())
        }
    }
}

fn json_of_plist(plist: &str) -> serde_json::Value {
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let d = tmp(&format!(
        "plist{}",
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::write(d.join("a.plist"), plist).unwrap();
    let lint = Command::new("/usr/bin/plutil")
        .args(["-lint"])
        .arg(d.join("a.plist"))
        .output()
        .unwrap();
    assert!(
        lint.status.success(),
        "plutil: {}",
        String::from_utf8_lossy(&lint.stdout)
    );
    let out = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(d.join("a.plist"))
        .output()
        .unwrap();
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn test_system_core_001_the_definition_is_valid_and_restarts_the_core_when_it_dies() {
    let d = tmp("def");
    let v = json_of_plist(&svc(&d).plist());
    assert_eq!(v["Label"], "dev.jarvis.test");
    assert_eq!(v["ProgramArguments"][0], "/opt/jarvis/jarvisd");
    assert_eq!(v["ProgramArguments"].as_array().unwrap().len(), 5);
    assert_eq!(v["RunAtLoad"], true);
    // Restart after a crash or a kill, but a clean exit (the owner stopped it) stays stopped.
    assert_eq!(v["KeepAlive"]["SuccessfulExit"], false);
    assert_eq!(
        v["ThrottleInterval"], 10,
        "a crash loop is slowed to one start every ten seconds"
    );
    assert_eq!(v["ExitTimeOut"], 20);
    assert_eq!(v["Umask"], 63, "files the core creates are private (077)");
    assert_eq!(
        v["StandardOutPath"],
        format!("{}/jarvisd.out", d.join("logs").display())
    );
}

#[test]
fn hostile_values_stay_values_and_cannot_add_keys_to_the_definition() {
    let d = tmp("evil");
    let mut s = svc(&d);
    s.args = vec![
        "</string><key>RunAtLoad</key><false/><string>".into(),
        "a&b<c>d\"e'f".into(),
        "--data".into(),
        "]]></array></dict><key>Evil</key><string>x".into(),
    ];
    let v = json_of_plist(&s.plist());
    let argv = v["ProgramArguments"].as_array().unwrap();
    assert_eq!(argv[1], "</string><key>RunAtLoad</key><false/><string>");
    assert_eq!(argv[2], "a&b<c>d\"e'f");
    assert_eq!(argv[4], "]]></array></dict><key>Evil</key><string>x");
    assert_eq!(v["RunAtLoad"], true, "the key was not overridden");
    assert!(v.get("Evil").is_none());
}

#[test]
fn unsafe_definitions_are_refused_before_anything_is_written() {
    let d = tmp("refuse");
    let good = svc(&d);
    assert!(good.validate().is_ok());
    for (what, f) in [
        (
            "empty label",
            Box::new(|s: &mut Service| s.label = String::new()) as Box<dyn Fn(&mut Service)>,
        ),
        (
            "path in label",
            Box::new(|s| s.label = "../../etc/evil".into()),
        ),
        ("slash in label", Box::new(|s| s.label = "a/b".into())),
        ("space in label", Box::new(|s| s.label = "a b".into())),
        ("dots in label", Box::new(|s| s.label = "a..b".into())),
        ("hidden label", Box::new(|s| s.label = ".hidden".into())),
        ("long label", Box::new(|s| s.label = "a".repeat(101))),
        (
            "relative program",
            Box::new(|s| s.program = "jarvisd".into()),
        ),
        ("relative logs", Box::new(|s| s.log_dir = "logs".into())),
        (
            "control character",
            Box::new(|s| s.args.push("a\nb".into())),
        ),
        ("too many args", Box::new(|s| s.args = vec!["x".into(); 33])),
        ("huge arg", Box::new(|s| s.args.push("x".repeat(1025)))),
    ] {
        let mut s = good.clone();
        f(&mut s);
        assert!(s.validate().is_err(), "{what}");
        let ctl = Recorder::default();
        assert!(install(&ctl, &d, 501, &s).is_err(), "{what}");
        assert!(
            ctl.calls.borrow().is_empty(),
            "{what}: launchctl must not be called"
        );
    }
    assert!(!d.join("Library").exists(), "nothing was written");
    assert!(uninstall(&Recorder::default(), &d, 501, "../x").is_err());
}

#[test]
fn install_writes_a_private_definition_and_loads_exactly_that_file() {
    let home = tmp("install");
    let ctl = Recorder::default();
    let s = svc(&home);
    let path = install(&ctl, &home, 501, &s).unwrap();
    assert_eq!(path, agent_path(&home, "dev.jarvis.test"));
    assert_eq!(
        path,
        home.join("Library/LaunchAgents/dev.jarvis.test.plist")
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), s.plist());
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);
    assert!(home.join("logs").is_dir());
    let calls = ctl.calls.borrow().clone();
    assert_eq!(
        calls,
        vec![
            vec!["bootout".to_string(), "gui/501/dev.jarvis.test".into()],
            vec![
                "bootstrap".to_string(),
                "gui/501".into(),
                path.to_string_lossy().into_owned()
            ],
        ],
        "an older copy is unloaded, then the new one is loaded into the user's own domain"
    );
    // Installing again replaces the definition (an upgrade) with the same two steps.
    let mut s2 = s.clone();
    s2.args.push("--http-port".into());
    s2.args.push("8123".into());
    install(&ctl, &home, 501, &s2).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains("8123"));
    assert_eq!(ctl.calls.borrow().len(), 4);
}

#[test]
fn a_refused_load_is_reported_as_an_error() {
    let home = tmp("refused");
    let ctl = Recorder {
        fail_on: Some("bootstrap"),
        ..Recorder::default()
    };
    let e = install(&ctl, &home, 501, &svc(&home)).unwrap_err();
    assert!(e.message.contains("launchctl refused"), "{}", e.message);
}

#[test]
fn uninstall_unloads_and_removes_and_is_safe_to_repeat() {
    let home = tmp("uninstall");
    let ctl = Recorder::default();
    install(&ctl, &home, 501, &svc(&home)).unwrap();
    ctl.calls.borrow_mut().clear();
    assert!(uninstall(&ctl, &home, 501, "dev.jarvis.test").unwrap());
    assert!(!agent_path(&home, "dev.jarvis.test").exists());
    assert_eq!(
        ctl.calls.borrow().as_slice(),
        [vec![
            "bootout".to_string(),
            "gui/501/dev.jarvis.test".into()
        ]]
    );
    // Nothing installed, and launchd does not know the label: not an error, and it says nothing was there.
    let none = Recorder {
        fail_on: Some("bootout"),
        ..Recorder::default()
    };
    assert!(!uninstall(&none, &home, 501, "dev.jarvis.test").unwrap());
    // Another agent's definition is never touched.
    std::fs::write(agent_path(&home, "dev.other"), "x").unwrap();
    uninstall(&Recorder::default(), &home, 501, "dev.jarvis.test").unwrap();
    assert!(agent_path(&home, "dev.other").exists());
}

#[test]
fn status_is_read_from_launchctl_output() {
    // Output as printed by `launchctl print gui/<uid>/<label>` (captured from this machine, trimmed).
    let sample = "gui/501/com.apple.Finder = {\n\tactive count = 8\n\tpath = /System/Library/LaunchAgents/com.apple.Finder.plist\n\ttype = LaunchAgent\n\tstate = running\n\tbundle id = com.apple.finder\n\n\tprogram = /System/Library/CoreServices/Finder.app/Contents/MacOS/Finder\n\tpid = 1234\n}\n";
    assert_eq!(
        parse_status(sample),
        Status {
            loaded: true,
            state: Some("running".into()),
            pid: Some(1234)
        }
    );
    assert_eq!(
        parse_status("state = waiting\n"),
        Status {
            loaded: true,
            state: Some("waiting".into()),
            pid: None
        }
    );
    assert_eq!(
        status(
            &Recorder {
                fail_on: Some("print"),
                ..Recorder::default()
            },
            501,
            "x"
        ),
        Status {
            loaded: false,
            state: None,
            pid: None
        }
    );
    assert_eq!(status(&Recorder::default(), 501, "x").pid, Some(4242));
}

fn jarvisd(args: &[&str], home: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_jarvisd"))
        .args(args)
        .env("HOME", home)
        .output()
        .unwrap()
}

#[test]
fn the_command_line_prints_freely_and_changes_nothing_without_yes() {
    let home = tmp("cli");
    let p = jarvisd(
        &[
            "service",
            "print",
            "--label",
            "dev.jarvis.cli",
            "--data",
            "/tmp/d",
            "--ipc",
            "/tmp/i",
            "--worker",
            "/tmp/w",
        ],
        &home,
    );
    assert!(p.status.success(), "{}", String::from_utf8_lossy(&p.stderr));
    let text = String::from_utf8_lossy(&p.stdout).into_owned();
    assert!(
        text.contains("<key>KeepAlive</key>")
            && text.contains("/tmp/d")
            && text.contains("launchctl bootstrap gui/")
    );
    for cmd in ["install", "uninstall"] {
        let o = jarvisd(&["service", cmd, "--label", "dev.jarvis.cli"], &home);
        assert!(!o.status.success(), "{cmd} must refuse without --yes");
        assert!(String::from_utf8_lossy(&o.stderr).contains("--yes"));
    }
    assert!(!home.join("Library").exists(), "nothing was written");
    let bad = jarvisd(&["service", "print", "--label", "../evil"], &home);
    assert!(!bad.status.success());
    assert!(!jarvisd(&["service", "dance"], &home).status.success());
}

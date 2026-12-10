//! The rules of `shell.run` (ADR-036). Nothing here starts a process.
use jarvis_tools::proc::{check, describe, parse, refusal, scan_tree, target_json, ProcEnv};
use serde_json::json;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jarvis-proc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("mkdir");
    std::fs::canonicalize(&d).expect("canon")
}

/// A fake machine: a system folder with `tool.exe`, and one owner folder.
struct World {
    base: PathBuf,
    env: ProcEnv,
    roots: Vec<PathBuf>,
}

fn world(name: &str) -> World {
    let base = scratch(name);
    let sys = base.join("sys");
    let work = base.join("work");
    std::fs::create_dir_all(&sys).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(sys.join("tool.exe"), b"x").unwrap();
    std::fs::write(sys.join("format.exe"), b"x").unwrap();
    World {
        env: ProcEnv {
            system_dir: sys.clone(),
            program_dirs: vec![sys],
            exe_suffix: true,
            owner_programs: true,
        },
        roots: vec![work],
        base,
    }
}

fn req(_w: &World, program: &str, args: &[&str], cwd: &Path) -> jarvis_tools::proc::Request {
    parse(&json!({"program": program, "args": args, "cwd": cwd.to_string_lossy()})).expect("parse")
}

#[test]
fn a_request_has_safe_defaults_and_firm_limits() {
    let r = parse(&json!({"program": "tool", "cwd": "/w"})).unwrap();
    assert_eq!((r.timeout_s, r.write, r.args.len()), (30, false, 0));
    assert!(
        parse(&json!({"program": "tool"})).is_err(),
        "folder required"
    );
    assert!(parse(&json!({"cwd": "/w"})).is_err(), "program required");
    for bad in [
        json!({"program":"t","cwd":"/w","timeout_s":0}),
        json!({"program":"t","cwd":"/w","timeout_s":121}),
        json!({"program":"t","cwd":"/w","args":"one string"}),
        json!({"program":"t","cwd":"/w","args":[1]}),
        json!({"program":"t","cwd":"/w","write":"yes"}),
        json!({"program":"t\u{0}x","cwd":"/w"}),
        json!({"program":"t","cwd":"/w","args":(0..65).map(|i| i.to_string()).collect::<Vec<_>>()}),
    ] {
        assert!(parse(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_request_too_long_to_approve_in_one_piece_is_refused() {
    let big = "a".repeat(1100);
    assert!(parse(&json!({"program":"t","cwd":"/w","args":[big]})).is_err());
    let ok = parse(&json!({"program":"t","cwd":"/w","args":["a".repeat(200)]})).unwrap();
    assert!(target_json(&ok).len() <= 1024);
}

#[test]
fn dangerous_commands_are_refused_without_asking() {
    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    for (prog, args) in [
        ("format.exe", s(&["c:"])),
        (r"C:\Windows\System32\diskpart.exe", s(&[])),
        ("bcdedit", s(&["/set"])),
        ("vssadmin", s(&["delete", "shadows"])),
        ("schtasks", s(&["/create"])),
        ("sc", s(&["stop", "x"])),
        ("takeown", s(&["/f", "x"])),
        ("icacls", s(&["x", "/grant"])),
        ("runas", s(&["/user:a", "b"])),
        ("net", s(&["user", "a", "b", "/add"])),
        ("net", s(&["localgroup", "administrators"])),
        ("reg", s(&["add", "HKLM\\x"])),
        ("reg", s(&["delete", "HKLM\\x"])),
        ("cipher", s(&["/w:c:\\"])),
        ("powershell", s(&["-EncodedCommand", "AAAA"])),
        ("powershell", s(&["-enc", "AAAA"])),
        ("powershell", s(&["-ec", "AAAA"])),
        ("powershell", s(&["-Command", "iex (x)"])),
        ("powershell", s(&["-Command", "Invoke-Expression $x"])),
        (
            "powershell",
            s(&["-Command", "(New-Object Net.WebClient).DownloadString('u')"]),
        ),
        ("cmd", s(&["/c", "format d:"])),
        ("cmd", s(&["/c", "echo a & diskpart"])),
        ("cmd", s(&["/c", "net user x"])),
        ("powershell", s(&["-Command", "reg add HKCU\\x"])),
    ] {
        assert!(refusal(prog, &args).is_some(), "{prog} {args:?}");
    }
}

#[test]
fn ordinary_commands_are_not_refused() {
    let s = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    for (prog, args) in [
        ("cmd", s(&["/c", "dir"])),
        (
            "powershell",
            s(&["-NoProfile", "-Command", "Get-ChildItem"]),
        ),
        ("cargo", s(&["test"])),
        ("net", s(&["view"])),
        ("reg", s(&["query", "HKCU\\x"])),
        ("cipher", s(&["/c"])),
        ("python", s(&["-e", "print(1)"])),
    ] {
        assert_eq!(refusal(prog, &args), None, "{prog} {args:?}");
    }
}

#[test]
fn a_program_is_found_in_the_system_folder_or_an_owner_folder_only() {
    let w = world("prog");
    let work = w.roots[0].clone();
    // bare name in the system folder, `.exe` added
    let c = check(&w.roots, &w.env, &req(&w, "tool", &["a"], &work)).expect("bare");
    assert!(c.program.ends_with("tool.exe"));
    // absolute path in an owner folder
    std::fs::write(work.join("mine.exe"), b"x").unwrap();
    let mine = work.join("mine.exe");
    assert!(check(
        &w.roots,
        &w.env,
        &req(&w, &mine.to_string_lossy(), &[], &work)
    )
    .is_ok());
    // an owner-folder program outside the working folder
    std::fs::create_dir_all(work.join("other")).unwrap();
    std::fs::write(work.join("other/x.exe"), b"x").unwrap();
    let x = work.join("other/x.exe");
    let sub = work.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    assert!(check(&w.roots, &w.env, &req(&w, &x.to_string_lossy(), &[], &sub)).is_err());
    assert!(check(
        &w.roots,
        &w.env,
        &req(&w, &x.to_string_lossy(), &[], &work.join("other"))
    )
    .is_ok());
    // absolute path elsewhere
    let elsewhere = w.base.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("evil.exe"), b"x").unwrap();
    let evil = elsewhere.join("evil.exe");
    assert!(check(
        &w.roots,
        &w.env,
        &req(&w, &evil.to_string_lossy(), &[], &work)
    )
    .is_err());
    // missing, relative, and a folder
    assert!(check(&w.roots, &w.env, &req(&w, "nothere", &[], &work)).is_err());
    assert!(check(&w.roots, &w.env, &req(&w, "sub/tool.exe", &[], &work)).is_err());
    let dir_as_prog = work.to_string_lossy().to_string();
    assert!(check(&w.roots, &w.env, &req(&w, &dir_as_prog, &[], &work)).is_err());
}

#[test]
fn the_refused_list_applies_to_the_real_program_name_too() {
    let w = world("realname");
    let work = w.roots[0].clone();
    assert!(check(&w.roots, &w.env, &req(&w, "format", &["c:"], &work)).is_err());
}

#[test]
fn the_working_folder_must_be_inside_an_owner_folder() {
    let w = world("cwd");
    let work = w.roots[0].clone();
    std::fs::create_dir_all(work.join("sub")).unwrap();
    assert!(
        check(&w.roots, &w.env, &req(&w, "tool", &[], &work)).is_ok(),
        "the root itself"
    );
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &work.join("sub"))).is_ok());
    let outside = w.base.join("sys");
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &outside)).is_err());
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &work.join("nope"))).is_err());
    assert!(
        check(&w.roots, &w.env, &req(&w, "tool", &[], &w.base)).is_err(),
        "parent of a root"
    );
    let escape = format!("{}/sub/../../sys", work.display());
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], Path::new(&escape))).is_err());
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_allowed_folder_is_not_followed() {
    let w = world("link");
    let work = w.roots[0].clone();
    std::os::unix::fs::symlink(w.base.join("sys"), work.join("out")).unwrap();
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &work.join("out"))).is_err());
}

#[test]
fn a_folder_that_holds_a_secret_is_refused_however_deep() {
    let w = world("secret");
    let work = w.roots[0].clone();
    std::fs::create_dir_all(work.join("a/b/c")).unwrap();
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &work)).is_ok());
    std::fs::write(work.join("a/b/c/.env"), b"KEY=1").unwrap();
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &work)).is_err());
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &work.join("a"))).is_err());
    std::fs::remove_file(work.join("a/b/c/.env")).unwrap();
    std::fs::write(work.join("server.pem"), b"x").unwrap();
    assert!(check(&w.roots, &w.env, &req(&w, "tool", &[], &work)).is_err());
}

#[test]
fn a_folder_too_big_or_too_deep_to_look_through_is_refused() {
    let d = scratch("big");
    for i in 0..5_001 {
        std::fs::write(d.join(format!("f{i}")), b"").unwrap();
    }
    assert!(scan_tree(&d).is_err());
    let d2 = scratch("deep");
    let mut p = d2.clone();
    for i in 0..10 {
        p = p.join(format!("d{i}"));
    }
    std::fs::create_dir_all(&p).unwrap();
    assert!(scan_tree(&d2).is_err());
}

#[test]
fn the_owner_is_told_everything_before_deciding() {
    let w = world("text");
    let work = w.roots[0].clone();
    let mut r = req(&w, "tool", &["-x", "a b"], &work);
    let t = describe(&check(&w.roots, &w.env, &r).unwrap());
    for needle in [
        "tool.exe",
        "[-x]",
        "[a b]",
        "Network off",
        "not change it",
        "30 s",
    ] {
        assert!(t.contains(needle), "{needle} in {t}");
    }
    r.write = true;
    let t = describe(&check(&w.roots, &w.env, &r).unwrap());
    assert!(t.contains("read and write"));
}

#[test]
fn the_worker_environment_is_built_from_nothing() {
    let w = world("env");
    let tmp = w.base.join("tmp");
    let e = jarvis_tools::proc::minimal_env(&w.env, &tmp);
    let keys: Vec<&str> = e.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        [
            "SystemRoot",
            "SystemDrive",
            "ComSpec",
            "PATH",
            "PATHEXT",
            "LOCALAPPDATA",
            "APPDATA",
            "USERPROFILE",
            "TEMP",
            "TMP"
        ]
    );
    // Everything profile-like points at the private folder, never at the owner's real profile.
    for k in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        assert!(
            e.iter()
                .any(|(ek, v)| ek == k && v == &tmp.to_string_lossy()),
            "{k}"
        );
    }
    assert!(e
        .iter()
        .any(|(k, v)| k == "TEMP" && v == &tmp.to_string_lossy()));
    // None of the parent's variables, whatever they are, is copied.
    for (k, _) in std::env::vars() {
        // Windows variable names are not case-sensitive (the system may report COMSPEC for ComSpec).
        if !keys.iter().any(|x| x.eq_ignore_ascii_case(&k)) {
            assert!(!e.iter().any(|(ek, _)| ek.eq_ignore_ascii_case(&k)), "{k}");
        }
    }
}

/// The macOS and Linux rules (ADR-042): system folders only, a bare name as it is, no program of the owner's.
fn unix_world(name: &str) -> (ProcEnv, Vec<PathBuf>, PathBuf) {
    let base = scratch(name);
    let (sys, work) = (base.join("bin"), base.join("work"));
    std::fs::create_dir_all(&sys).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(sys.join("cat"), b"x").unwrap();
    std::fs::write(sys.join("sudo"), b"x").unwrap();
    std::fs::write(work.join("tool.sh"), b"echo").unwrap();
    let env = ProcEnv {
        system_dir: sys.clone(),
        program_dirs: vec![sys],
        exe_suffix: false,
        owner_programs: false,
    };
    (env, vec![work.clone()], work)
}

#[test]
fn on_unix_a_system_program_is_found_by_its_bare_name_and_an_own_program_is_refused() {
    let (env, roots, work) = unix_world("unix-a");
    let ok = parse(&json!({"program": "cat", "args": ["a.txt"], "cwd": work.to_string_lossy()}))
        .unwrap();
    let c = check(&roots, &env, &ok).expect("cat is a system program");
    assert!(c.program.ends_with("cat"));
    let own = work.join("tool.sh");
    let r =
        parse(&json!({"program": own.to_string_lossy(), "cwd": work.to_string_lossy()})).unwrap();
    let why = check(&roots, &env, &r).unwrap_err();
    assert!(why.contains("only system programs"), "{why}");
    // The way to run a script is a system interpreter, which is a system program.
    assert!(refusal("/bin/sh", &["tool.sh".into()]).is_none());
}

#[test]
fn on_unix_privilege_accounts_disks_and_services_are_refused_by_name_and_inside_arguments() {
    for (p, a) in [
        ("sudo", vec!["ls"]),
        ("/usr/bin/sudo", vec!["ls"]),
        ("diskutil", vec!["eraseDisk"]),
        ("/usr/bin/osascript", vec!["-e", "x"]),
        ("/bin/sh", vec!["-c", "launchctl list"]),
        ("/bin/sh", vec!["-c", "echo hi; security dump-keychain"]),
        ("/bin/sh", vec!["-c", "x | sudo tee /etc/hosts"]),
        ("dd", vec!["if=/dev/zero"]),
    ] {
        let args: Vec<String> = a.iter().map(|s| s.to_string()).collect();
        assert!(refusal(p, &args).is_some(), "{p} {a:?}");
    }
    // Ordinary words that merely contain a refused name are not refused.
    assert!(refusal(
        "/bin/echo",
        &["sudoku".into(), "dd-mm".into(), "resume".into()]
    )
    .is_none());
    // And the unix list does not break the system program check: the program is also found only if it
    // lies in a system folder.
    let (env, roots, work) = unix_world("unix-b");
    let r = parse(&json!({"program": "sudo", "cwd": work.to_string_lossy()})).unwrap();
    assert!(check(&roots, &env, &r).is_err());
}

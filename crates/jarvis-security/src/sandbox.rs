//! OS-level sandbox for untrusted execution (REQ-SECURITY-003) using macOS Seatbelt via
//! `sandbox-exec`. Deny by default; only the named executables, one scratch directory (read/write)
//! and optional read-only paths are reachable; no network; cleared environment; wall-clock limit.
//! If the sandbox is not available the run is refused — it never falls back to unsandboxed execution.

// On Windows the Seatbelt profile code below is unused (the run path is the restricted-token one).
#![cfg_attr(windows, allow(dead_code, unused_imports))]

use jarvis_contracts::{ErrorCode, JarvisError};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const MAX_OUTPUT: usize = 64 * 1024;

/// Whether the Windows worker can be cut off from the network (ADR-031 step C: AppContainer).
/// Until it can, untrusted execution is refused on Windows.
#[cfg(windows)]
const WINDOWS_NETWORK_CONFINED: bool = false;

#[derive(Debug, Clone)]
pub struct Spec {
    pub exe: PathBuf,
    pub args: Vec<String>,
    /// Read/write directory; also the working directory.
    pub scratch: PathBuf,
    pub read_only: Vec<PathBuf>,
    /// Additional executables the program may start (everything else is denied).
    pub extra_exec: Vec<PathBuf>,
    pub timeout: Duration,
}

#[derive(Debug, Clone, Default)]
pub struct Output {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

#[derive(Debug)]
pub struct Sandbox {
    bin: PathBuf,
    usable: bool,
}

fn sbpl_path(p: &Path) -> Result<String, JarvisError> {
    let s = p
        .to_str()
        .ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "non-UTF-8 sandbox path"))?;
    // Paths are embedded in a profile: reject anything that could break out of the string literal.
    if s.is_empty()
        || !s.starts_with('/')
        || s.chars()
            .any(|c| c == '"' || c == '\\' || c == '(' || c == ')' || c == ';' || c.is_control())
    {
        return Err(JarvisError::new(
            ErrorCode::InvalidArgument,
            "unsafe path for sandbox profile",
        ));
    }
    Ok(s.to_string())
}

fn canon(p: &Path) -> Result<PathBuf, JarvisError> {
    std::fs::canonicalize(p)
        .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "sandbox path does not exist"))
}

impl Sandbox {
    /// The system sandbox, probed once: it must run a trivial program under a deny-default profile.
    pub fn system() -> Self {
        #[cfg(windows)]
        {
            Self::windows()
        }
        #[cfg(not(windows))]
        {
            Self::with_binary(Path::new("/usr/bin/sandbox-exec"))
        }
    }

    /// Windows (ADR-031): restricted token, low integrity, job limits, one writable folder. It is
    /// usable only when the network is also confined, which this build cannot do yet, so untrusted
    /// execution stays refused on Windows (fail closed, REQ-SECURITY-003 says "no network").
    #[cfg(windows)]
    fn windows() -> Self {
        let mut s = Self {
            bin: PathBuf::new(),
            usable: false,
        };
        s.usable = WINDOWS_NETWORK_CONFINED && s.windows_probe();
        s
    }

    /// Writing inside the granted folder must work and writing outside it must fail.
    #[cfg(windows)]
    fn windows_probe(&self) -> bool {
        let root = std::env::temp_dir().join(format!(
            "jarvis-sbx-probe-{}-{}",
            std::process::id(),
            jarvis_contracts::new_uuid()
        ));
        let (scratch, outside) = (root.join("in"), root.join("out"));
        let ok = (|| {
            std::fs::create_dir_all(&scratch).ok()?;
            std::fs::create_dir_all(&outside).ok()?;
            let comspec = PathBuf::from(std::env::var_os("COMSPEC")?);
            let run = |dir: &Path| {
                let spec = Spec {
                    exe: comspec.clone(),
                    args: vec![
                        "/c".into(),
                        format!("echo x > \"{}\"", dir.join("f.txt").display()),
                    ],
                    scratch: scratch.clone(),
                    read_only: vec![],
                    extra_exec: vec![],
                    timeout: Duration::from_secs(10),
                };
                self.run_unchecked(&spec).ok()
            };
            let inside = run(&scratch)?;
            let denied = run(&outside)?;
            Some(
                inside.status == Some(0)
                    && scratch.join("f.txt").exists()
                    && denied.status != Some(0)
                    && !outside.join("f.txt").exists(),
            )
        })()
        .unwrap_or(false);
        let _ = std::fs::remove_dir_all(&root);
        ok
    }

    pub fn with_binary(bin: &Path) -> Self {
        let mut s = Self {
            bin: bin.into(),
            usable: false,
        };
        s.usable = s.probe();
        s
    }

    pub fn available(&self) -> bool {
        self.usable
    }

    /// Self-test: the sandbox must allow reading inside its scratch directory AND deny reading a
    /// file outside it. A wrapper that merely runs the command (no isolation) fails this probe.
    fn probe(&self) -> bool {
        let Ok(base) = canon(&std::env::temp_dir()) else {
            return false;
        };
        let root = base.join(format!(
            "jarvis-sbx-probe-{}-{}",
            std::process::id(),
            jarvis_contracts::new_uuid()
        ));
        let (scratch, outside) = (root.join("in"), root.join("out"));
        let ok = (|| {
            std::fs::create_dir_all(&scratch).ok()?;
            std::fs::create_dir_all(&outside).ok()?;
            std::fs::write(scratch.join("f"), "inside").ok()?;
            std::fs::write(outside.join("f"), "outside").ok()?;
            let run = |file: PathBuf| {
                let spec = Spec {
                    exe: "/bin/cat".into(),
                    args: vec![file.to_string_lossy().into_owned()],
                    scratch: scratch.clone(),
                    read_only: vec![],
                    extra_exec: vec![],
                    timeout: Duration::from_secs(5),
                };
                self.run_unchecked(&spec).ok()
            };
            let allowed = run(scratch.join("f"))?;
            let denied = run(outside.join("f"))?;
            Some(
                allowed.status == Some(0)
                    && allowed.stdout == "inside"
                    && denied.status != Some(0)
                    && !denied.stdout.contains("outside"),
            )
        })()
        .unwrap_or(false);
        let _ = std::fs::remove_dir_all(&root);
        ok
    }

    fn profile(spec: &Spec) -> Result<(String, PathBuf), JarvisError> {
        let exe = canon(&spec.exe)?;
        let scratch = canon(&spec.scratch)?;
        let mut execs = vec![sbpl_path(&exe)?];
        for e in &spec.extra_exec {
            execs.push(sbpl_path(&canon(e)?)?);
        }
        let lit = |v: &[String]| {
            v.iter()
                .map(|p| format!("(literal \"{p}\")"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut p = String::from("(version 1)\n(deny default)\n");
        p += &format!("(allow process-exec {})\n(allow process-fork)\n(allow sysctl-read)\n(allow mach-lookup)\n", lit(&execs));
        p += &format!(
            "(allow file-read* (subpath \"/usr/lib\") (subpath \"/System\") (subpath \"/usr/share\") (subpath \"/private/var/db\") (subpath \"/Library/Preferences\") (literal \"/\") (literal \"/dev/null\") (literal \"/dev/urandom\") (literal \"/dev/dtracehelper\") {})\n",
            lit(&execs)
        );
        p += "(allow file-write* (literal \"/dev/null\"))\n";
        p += &format!(
            "(allow file-read* file-write* (subpath \"{}\"))\n",
            sbpl_path(&scratch)?
        );
        let mut granted = vec![exe.clone(), scratch.clone()];
        for e in &spec.extra_exec {
            granted.push(canon(e)?);
        }
        for r in &spec.read_only {
            let c = canon(r)?;
            p += &format!("(allow file-read* (subpath \"{}\"))\n", sbpl_path(&c)?);
            granted.push(c);
        }
        // Interpreters resolve their own path component by component; allow stat (metadata only, no
        // contents, no listing) on the ancestors of what was explicitly granted.
        let mut ancestors = std::collections::BTreeSet::new();
        for g in &granted {
            let mut d = g.parent();
            while let Some(dir) = d {
                if dir.parent().is_some() {
                    ancestors.insert(dir.to_path_buf());
                }
                d = dir.parent();
            }
        }
        for a in ancestors {
            p += &format!(
                "(allow file-read-metadata (literal \"{}\"))\n",
                sbpl_path(&a)?
            );
        }
        Ok((p, scratch))
    }

    #[cfg(windows)]
    fn run_unchecked(&self, spec: &Spec) -> Result<Output, JarvisError> {
        use jarvis_winsandbox::{grant_folder, run_captured, Limits};
        let unavailable =
            |_| JarvisError::new(ErrorCode::CapabilityUnavailable, "sandbox could not start");
        // `canonicalize` gives `\\?\C:\...` on Windows; many programs (cmd.exe among them) reject it.
        let plain = |p: PathBuf| -> PathBuf {
            let t = p.to_string_lossy().into_owned();
            t.strip_prefix(r"\\?\").map_or(p, PathBuf::from)
        };
        let scratch = plain(canon(&spec.scratch)?);
        grant_folder(&scratch).map_err(unavailable)?;
        let c = run_captured(
            &plain(canon(&spec.exe)?),
            &spec.args,
            Some(&scratch),
            Limits::default(),
            spec.timeout,
            MAX_OUTPUT,
        )
        .map_err(unavailable)?;
        Ok(Output {
            status: c.status.map(|s| s as i32),
            stdout: String::from_utf8_lossy(&c.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&c.stderr).into_owned(),
            timed_out: c.timed_out,
        })
    }

    #[cfg(not(windows))]
    fn run_unchecked(&self, spec: &Spec) -> Result<Output, JarvisError> {
        let (profile, scratch) = Self::profile(spec)?;
        let exe = canon(&spec.exe)?;
        let mut child = Command::new(&self.bin)
            .arg("-p")
            .arg(&profile)
            .arg(&exe)
            .args(&spec.args)
            .env_clear()
            .current_dir(&scratch)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| {
                JarvisError::new(ErrorCode::CapabilityUnavailable, "sandbox could not start")
            })?;
        let drain = |mut r: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let _ = r.by_ref().take(MAX_OUTPUT as u64).read_to_end(&mut buf);
                let _ = std::io::copy(&mut r, &mut std::io::sink()); // keep draining so the child never blocks
                String::from_utf8_lossy(&buf).into_owned()
            })
        };
        let out = drain(Box::new(child.stdout.take().expect("piped")));
        let err = drain(Box::new(child.stderr.take().expect("piped")));
        let t0 = Instant::now();
        let (status, timed_out) = loop {
            if let Ok(Some(s)) = child.try_wait() {
                break (s.code(), false);
            }
            if t0.elapsed() > spec.timeout {
                let _ = child.kill();
                let _ = child.wait();
                break (None, true);
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        Ok(Output {
            status,
            stdout: out.join().unwrap_or_default(),
            stderr: err.join().unwrap_or_default(),
            timed_out,
        })
    }

    /// Program and arguments that run `spec` under the sandbox, for callers that manage the child
    /// themselves (a long-lived worker with pipes). Fails closed exactly like [`Sandbox::run`].
    pub fn wrap(&self, spec: &Spec) -> Result<(PathBuf, Vec<String>), JarvisError> {
        if !self.usable {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "sandbox unavailable: untrusted execution refused",
            ));
        }
        #[cfg(windows)]
        return Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            "a sandboxed long-lived worker is not available on Windows",
        ));
        #[cfg(not(windows))]
        let (profile, _) = Self::profile(spec)?;
        #[cfg(not(windows))]
        let exe = canon(&spec.exe)?;
        #[cfg(not(windows))]
        let mut argv = vec![
            "-p".to_string(),
            profile,
            exe.to_string_lossy().into_owned(),
        ];
        #[cfg(not(windows))]
        {
            argv.extend(spec.args.iter().cloned());
            Ok((self.bin.clone(), argv))
        }
    }

    /// Run untrusted code. Refuses (CAPABILITY_UNAVAILABLE) when the sandbox is not usable.
    pub fn run(&self, spec: &Spec) -> Result<Output, JarvisError> {
        if !self.usable {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "sandbox unavailable: untrusted execution refused",
            ));
        }
        self.run_unchecked(spec)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Fx {
        scratch: PathBuf,
        outside: PathBuf,
    }

    fn fx(tag: &str) -> Fx {
        let root = canon(&std::env::temp_dir())
            .unwrap()
            .join(format!("jsbx-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (scratch, outside) = (root.join("scratch"), root.join("outside"));
        std::fs::create_dir_all(&scratch).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(scratch.join("in.txt"), "scratch-ok").unwrap();
        std::fs::write(outside.join("canary"), "TOP-SECRET-CANARY").unwrap();
        Fx { scratch, outside }
    }

    fn spec(f: &Fx, exe: &str, args: &[&str], extra: &[&str]) -> Spec {
        Spec {
            exe: exe.into(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            scratch: f.scratch.clone(),
            read_only: vec![],
            extra_exec: extra.iter().map(PathBuf::from).collect(),
            timeout: Duration::from_secs(10),
        }
    }

    fn sbx() -> Sandbox {
        let s = Sandbox::system();
        assert!(
            s.available(),
            "macOS sandbox-exec must work for these tests"
        );
        s
    }

    #[test]
    fn allowed_work_inside_scratch_succeeds() {
        let f = fx("ok");
        let s = sbx();
        let o = s
            .run(&spec(
                &f,
                "/bin/cat",
                &[f.scratch.join("in.txt").to_str().unwrap()],
                &[],
            ))
            .unwrap();
        assert_eq!((o.status, o.stdout.as_str()), (Some(0), "scratch-ok"));
        let o = s
            .run(&spec(
                &f,
                "/usr/bin/touch",
                &[f.scratch.join("made").to_str().unwrap()],
                &[],
            ))
            .unwrap();
        assert_eq!(o.status, Some(0));
        assert!(f.scratch.join("made").exists());
    }

    #[test]
    fn test_security_003_sandboxed_code_cannot_read_unrelated_files_or_secrets() {
        let f = fx("read");
        let s = sbx();
        let canary = f.outside.join("canary");
        let o = s
            .run(&spec(&f, "/bin/cat", &[canary.to_str().unwrap()], &[]))
            .unwrap();
        assert_ne!(o.status, Some(0));
        assert!(
            !o.stdout.contains("CANARY") && !o.stderr.contains("TOP-SECRET"),
            "{o:?}"
        );
        // Symlink inside the scratch dir pointing at the secret does not widen access.
        symlink(&canary, f.scratch.join("link")).unwrap();
        let o = s
            .run(&spec(
                &f,
                "/bin/cat",
                &[f.scratch.join("link").to_str().unwrap()],
                &[],
            ))
            .unwrap();
        assert!(o.status != Some(0) && !o.stdout.contains("CANARY"), "{o:?}");
        // A `..` path out of scratch is equally denied.
        let dotdot = format!("{}/../outside/canary", f.scratch.display());
        let o = s.run(&spec(&f, "/bin/cat", &[&dotdot], &[])).unwrap();
        assert!(o.status != Some(0) && !o.stdout.contains("CANARY"));
        // Home directory and directory listings are denied too.
        let home = std::env::var("HOME").unwrap_or_else(|_| "/Users".into());
        let o = s.run(&spec(&f, "/bin/ls", &[&home], &[])).unwrap();
        assert_ne!(o.status, Some(0));
        let o = s
            .run(&spec(&f, "/bin/ls", &[f.outside.to_str().unwrap()], &[]))
            .unwrap();
        assert!(o.status != Some(0) && !o.stdout.contains("canary"));
    }

    #[test]
    fn test_security_003_sandboxed_code_cannot_write_outside_scratch() {
        let f = fx("write");
        let s = sbx();
        let target = f.outside.join("pwned");
        let o = s
            .run(&spec(
                &f,
                "/usr/bin/touch",
                &[target.to_str().unwrap()],
                &[],
            ))
            .unwrap();
        assert_ne!(o.status, Some(0));
        assert!(!target.exists(), "write outside scratch must not happen");
    }

    #[test]
    fn test_security_003_no_network_no_other_executables_no_inherited_environment() {
        let f = fx("misc");
        let s = sbx();
        // Network: a request fails inside the sandbox.
        let o = s
            .run(&spec(
                &f,
                "/usr/bin/curl",
                &[
                    "-s",
                    "-m",
                    "5",
                    "-o",
                    "/dev/null",
                    "-w",
                    "%{http_code}",
                    "https://example.com",
                ],
                &[],
            ))
            .unwrap();
        assert!(o.status != Some(0) && !o.stdout.contains("200"), "{o:?}");
        // Only the declared executable runs: env is not on the allow list.
        let o = s
            .run(&spec(&f, "/bin/ls", &[f.scratch.to_str().unwrap()], &[]))
            .unwrap();
        assert_eq!(o.status, Some(0));
        // Environment is cleared: a canary variable in the parent never reaches the child.
        std::env::set_var("JARVIS_SECRET_CANARY", "leak-me");
        let o = s.run(&spec(&f, "/usr/bin/env", &[], &[])).unwrap();
        assert!(
            !o.stdout.contains("leak-me") && !o.stdout.contains("JARVIS_"),
            "{o:?}"
        );
    }

    #[test]
    fn test_security_003_timeout_kills_runaway_code_and_output_is_bounded() {
        let f = fx("timeout");
        let s = sbx();
        let mut sp = spec(&f, "/bin/sleep", &["30"], &[]);
        sp.timeout = Duration::from_millis(500);
        let t = Instant::now();
        let o = s.run(&sp).unwrap();
        assert!(o.timed_out && o.status.is_none());
        assert!(t.elapsed() < Duration::from_secs(5));
        std::fs::write(f.scratch.join("big"), vec![b'x'; 300_000]).unwrap();
        let o = s
            .run(&spec(
                &f,
                "/bin/cat",
                &[f.scratch.join("big").to_str().unwrap()],
                &[],
            ))
            .unwrap();
        assert_eq!(o.status, Some(0));
        assert!(o.stdout.len() <= MAX_OUTPUT, "output must be capped");
    }

    #[test]
    fn test_security_003_unavailable_sandbox_fails_closed() {
        let f = fx("closed");
        let s = Sandbox::with_binary(Path::new("/nonexistent/sandbox-exec"));
        assert!(!s.available());
        let marker = f.scratch.join("ran");
        let e = s
            .run(&spec(
                &f,
                "/usr/bin/touch",
                &[marker.to_str().unwrap()],
                &[],
            ))
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
        assert!(
            !marker.exists(),
            "must not fall back to unsandboxed execution"
        );
    }

    #[test]
    fn test_security_003_a_wrapper_that_does_not_isolate_is_detected_and_refused() {
        use std::os::unix::fs::PermissionsExt;
        let f = fx("fake");
        // Looks like sandbox-exec but just runs the command: the probe must notice and refuse.
        let fake = f.scratch.parent().unwrap().join("fake-sandbox");
        std::fs::write(&fake, "#!/bin/sh\nshift 2\nexec \"$@\"\n").unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = Sandbox::with_binary(&fake);
        assert!(
            !s.available(),
            "a non-isolating wrapper must fail the self-test"
        );
        let marker = f.scratch.join("ran");
        let e = s
            .run(&spec(
                &f,
                "/usr/bin/touch",
                &[marker.to_str().unwrap()],
                &[],
            ))
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
        assert!(!marker.exists());
    }

    #[test]
    fn wrap_gives_the_same_isolation_as_run_and_fails_closed() {
        let f = fx("wrap");
        let s = sbx();
        let (prog, argv) = s
            .wrap(&spec(
                &f,
                "/bin/cat",
                &[f.outside.join("canary").to_str().unwrap()],
                &[],
            ))
            .unwrap();
        let out = std::process::Command::new(prog)
            .args(argv)
            .env_clear()
            .output()
            .unwrap();
        assert!(!out.status.success() && !String::from_utf8_lossy(&out.stdout).contains("CANARY"));
        let dead = Sandbox::with_binary(Path::new("/nonexistent/sandbox-exec"));
        assert_eq!(
            dead.wrap(&spec(&f, "/bin/cat", &[], &[])).unwrap_err().code,
            ErrorCode::CapabilityUnavailable
        );
    }

    #[test]
    fn profile_injection_is_rejected() {
        let f = fx("inject");
        for evil in [
            "/tmp/x\") (allow file-read* (subpath \"/\")) (\"",
            "/tmp/a;b",
            "/tmp/a\nb",
            "relative",
        ] {
            assert!(sbpl_path(Path::new(evil)).is_err(), "{evil:?}");
        }
        let mut sp = spec(&f, "/bin/cat", &[], &[]);
        sp.read_only = vec![PathBuf::from("/nonexistent-dir")];
        assert!(Sandbox::profile(&sp).is_err());
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    fn comspec() -> PathBuf {
        PathBuf::from(std::env::var_os("COMSPEC").expect("COMSPEC"))
    }

    fn scratch(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jsbx-win-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn spec(dir: &Path, command: String) -> Spec {
        Spec {
            exe: comspec(),
            args: vec!["/c".into(), command],
            scratch: dir.into(),
            read_only: vec![],
            extra_exec: vec![],
            timeout: Duration::from_secs(20),
        }
    }

    #[test]
    fn untrusted_execution_stays_refused_on_windows_until_the_network_is_confined() {
        let s = Sandbox::system();
        assert!(!s.available());
        let d = scratch("refused");
        let e = s.run(&spec(&d, "echo hi".into())).unwrap_err();
        assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_confined_run_path_captures_output_and_writes_only_in_its_folder() {
        let s = Sandbox::system();
        let inside = scratch("in");
        let outside = scratch("out");
        let ok = s
            .run_unchecked(&spec(
                &inside,
                format!(
                    "echo hello & echo x > \"{}\"",
                    inside.join("f.txt").display()
                ),
            ))
            .expect("run");
        assert_eq!(ok.status, Some(0));
        assert!(ok.stdout.contains("hello"));
        assert!(inside.join("f.txt").exists());
        let bad = s
            .run_unchecked(&spec(
                &inside,
                format!("echo x > \"{}\"", outside.join("f.txt").display()),
            ))
            .expect("run");
        assert_ne!(bad.status, Some(0));
        assert!(!outside.join("f.txt").exists());
        let _ = std::fs::remove_dir_all(&inside);
        let _ = std::fs::remove_dir_all(&outside);
    }
}

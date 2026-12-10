//! Running one job inside the runner's own folder (ADR-042). Safe Rust only: limits come from `ulimit`
//! in a tiny bash wrapper (`/bin/bash` exists on macOS and Linux; `ulimit -u` is not in every `sh`) and the process group, not from `unsafe` calls.

use crate::stream::{self, Entry, Limits, StreamError};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Where system programs may come from. A program of the owner's must lie in the copied folder.
pub const SYSTEM_DIRS: [&str; 4] = ["/bin", "/usr/bin", "/sbin", "/usr/sbin"];
const MAX_OUT: usize = 64 * 1024;
const MAX_ARGS: usize = 64;
const MAX_TIMEOUT_S: u64 = 120;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Job {
    /// An absolute system path, or a path starting `./` inside the copied folder.
    pub program: String,
    pub args: Vec<String>,
    pub timeout_s: u64,
    pub write: bool,
    /// The most processes this user may have at once while the job runs. The core works it out (it is
    /// outside the sandbox and can look at the process list); the runner cannot, and refuses a job
    /// without a sensible value instead of running with no limit.
    pub max_procs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Outcome {
    pub status: Option<i32>,
    pub timed_out: bool,
    pub stdout: String,
    pub stderr: String,
    pub ms: u64,
    /// Set when the job did not run at all (refused or the limits could not be set).
    pub refused: Option<String>,
}

fn refused(why: &str) -> Outcome {
    Outcome {
        status: None,
        timed_out: false,
        stdout: String::new(),
        stderr: String::new(),
        ms: 0,
        refused: Some(why.to_string()),
    }
}

fn is_system(p: &str) -> bool {
    let path = Path::new(p);
    path.is_absolute()
        && path
            .components()
            .all(|c| !matches!(c, std::path::Component::ParentDir))
        && SYSTEM_DIRS
            .iter()
            .any(|d| path.parent().is_some_and(|x| x == Path::new(d)))
}

/// How many processes this user already has. For the core, which sets `Job::max_procs` a little above it.
pub fn user_process_count() -> Option<u64> {
    let uid = Command::new("/usr/bin/id").arg("-u").output().ok()?;
    let uid = String::from_utf8_lossy(&uid.stdout).trim().to_string();
    if uid.is_empty() || !uid.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let ps = Command::new("/bin/ps").args(["-u", &uid]).output().ok()?;
    Some(String::from_utf8_lossy(&ps.stdout).lines().count() as u64)
}

fn drain(mut r: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0u8; 4096];
        while let Ok(n) = r.read(&mut buf) {
            if n == 0 {
                break;
            }
            if kept.len() < MAX_OUT {
                let room = MAX_OUT - kept.len();
                kept.extend_from_slice(&buf[..n.min(room)]);
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}

/// Run `job` with `entries` unpacked under `base/work`. Returns the outcome and, when `write` is set, what
/// changed. `base` must be a folder this process may write (its container). It is left for the caller to remove.
pub fn run_job(
    base: &Path,
    job: &Job,
    entries: &[Entry],
    lim: &Limits,
) -> Result<(Outcome, Vec<Entry>), StreamError> {
    if job.args.len() > MAX_ARGS || job.timeout_s == 0 || job.timeout_s > MAX_TIMEOUT_S {
        return Ok((refused("the job is outside the limits"), vec![]));
    }
    if job.program.contains('\0') || job.args.iter().any(|a| a.contains('\0')) {
        return Ok((refused("text with a NUL character is not allowed"), vec![]));
    }
    let work = base.join("work");
    let (home, tmp) = (base.join("home"), base.join("tmp"));
    for d in [&work, &home, &tmp] {
        std::fs::create_dir_all(d)?;
    }
    stream::unpack(&work, entries, lim)?;
    let program: PathBuf = if is_system(&job.program) {
        PathBuf::from(&job.program)
    } else if let Some(rel) = job.program.strip_prefix("./") {
        if !stream::valid_rel_path(rel, lim.max_depth) {
            return Ok((refused("the program path is not allowed"), vec![]));
        }
        work.join(rel)
    } else {
        return Ok((
            refused("the program is not in a system folder or the copied folder"),
            vec![],
        ));
    };
    if job.max_procs < 16 || job.max_procs > 100_000 {
        return Ok((
            refused("the process limit is missing, so nothing was started"),
            vec![],
        ));
    }
    let script = format!(
        "ulimit -u {} && ulimit -t {} && ulimit -f 65536 && exec \"$@\"",
        job.max_procs,
        job.timeout_s + 5
    );
    let t0 = Instant::now();
    let mut cmd = Command::new("/bin/bash");
    cmd.arg("-c")
        .arg(script)
        .arg("sh")
        .arg(&program)
        .args(&job.args)
        .current_dir(&work)
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", &home)
        .env("TMPDIR", &tmp)
        .env("LANG", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = cmd.spawn()?;
    let out = drain(child.stdout.take().expect("piped"));
    let err = drain(child.stderr.take().expect("piped"));
    let deadline = t0 + Duration::from_secs(job.timeout_s);
    let mut timed_out = false;
    let status = loop {
        if let Some(s) = child.try_wait()? {
            break s.code();
        }
        if Instant::now() >= deadline {
            timed_out = true;
            // The whole group, so nothing the program started survives.
            let _ = Command::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let outcome = Outcome {
        status,
        timed_out,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
        ms: t0.elapsed().as_millis() as u64,
        refused: None,
    };
    let changes = if job.write {
        let after = stream::pack_dir(&work, lim)?;
        stream::diff(entries, &after)
    } else {
        Vec::new()
    };
    Ok((outcome, changes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stream::Kind;

    fn base(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("jarvis-runner-run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn job(program: &str, args: &[&str], write: bool) -> Job {
        Job {
            program: program.into(),
            args: args.iter().map(|s| s.to_string()).collect(),
            timeout_s: 10,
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
    fn a_system_program_runs_in_the_copied_folder_and_its_output_comes_back() {
        let b = base("cat");
        let (o, ch) = run_job(
            &b,
            &job("/bin/cat", &["a.txt"], false),
            &[file("a.txt", b"hello")],
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(o.status, Some(0));
        assert_eq!(o.stdout, "hello");
        assert!(ch.is_empty(), "a run without write returns no changes");
    }

    #[test]
    fn changes_are_returned_only_when_write_was_approved() {
        let b = base("write");
        let es = [file("a.txt", b"one")];
        let sh = job(
            "/bin/sh",
            &["-c", "echo two > a.txt; echo n > new.txt; rm a.txt"],
            true,
        );
        let (o, ch) = run_job(&b, &sh, &es, &Limits::default()).unwrap();
        assert_eq!(o.status, Some(0));
        let kinds: Vec<_> = ch.iter().map(|e| (e.path.as_str(), e.kind)).collect();
        assert!(kinds.contains(&("new.txt", Kind::File)));
        assert!(kinds.contains(&("a.txt", Kind::Delete)));
        let b2 = base("write2");
        let ro = job("/bin/sh", &["-c", "echo two > a.txt"], false);
        let (_, ch) = run_job(&b2, &ro, &es, &Limits::default()).unwrap();
        assert!(ch.is_empty());
    }

    #[test]
    fn programs_outside_system_folders_and_the_copy_are_refused() {
        let es = [file("a.txt", b"x")];
        for p in [
            "/tmp/evil",
            "/usr/local/bin/x",
            "/bin/../tmp/x",
            "relative",
            "./../x",
            "/usr/bin/sub/x",
        ] {
            let (o, _) =
                run_job(&base("ref"), &job(p, &[], false), &es, &Limits::default()).unwrap();
            assert!(o.refused.is_some(), "{p}");
            assert_eq!(o.status, None);
        }
    }

    #[test]
    fn the_environment_holds_nothing_from_the_parent() {
        // SAFETY-free check: set a variable here, the child must not see it.
        let b = base("env");
        std::env::set_var("JARVIS_SECRET_PROBE", "leak");
        let (o, _) = run_job(
            &b,
            &job("/usr/bin/env", &[], false),
            &[],
            &Limits::default(),
        )
        .unwrap();
        assert!(!o.stdout.contains("JARVIS_SECRET_PROBE"));
        assert!(o.stdout.contains("PATH=/usr/bin:/bin:/usr/sbin:/sbin"));
        assert!(o
            .stdout
            .contains(&format!("HOME={}", b.join("home").display())));
    }

    #[test]
    fn a_program_that_runs_too_long_is_killed_with_what_it_started() {
        let b = base("slow");
        let mut j = job("/bin/sh", &["-c", "sleep 30 & sleep 30"], false);
        j.timeout_s = 1;
        let t = Instant::now();
        let (o, _) = run_job(&b, &j, &[], &Limits::default()).unwrap();
        assert!(o.timed_out);
        assert!(t.elapsed() < Duration::from_secs(8), "{:?}", t.elapsed());
    }

    #[test]
    fn output_is_capped() {
        let b = base("big");
        let j = job("/bin/sh", &["-c", "yes | head -c 500000"], false);
        let (o, _) = run_job(&b, &j, &[], &Limits::default()).unwrap();
        assert_eq!(o.stdout.len(), MAX_OUT);
    }

    #[test]
    fn a_job_without_a_process_limit_is_refused() {
        let mut j = job("/bin/echo", &[], false);
        j.max_procs = 0;
        let (o, _) = run_job(&base("noproc"), &j, &[], &Limits::default()).unwrap();
        assert!(o.refused.is_some());
        assert_eq!(o.status, None);
    }

    #[test]
    fn job_limits_are_enforced() {
        let b = base("lim");
        let mut j = job("/bin/echo", &[], false);
        j.timeout_s = 0;
        assert!(run_job(&b, &j, &[], &Limits::default())
            .unwrap()
            .0
            .refused
            .is_some());
        j.timeout_s = MAX_TIMEOUT_S + 1;
        assert!(run_job(&b, &j, &[], &Limits::default())
            .unwrap()
            .0
            .refused
            .is_some());
        j.timeout_s = 5;
        j.args = vec!["x".into(); MAX_ARGS + 1];
        assert!(run_job(&b, &j, &[], &Limits::default())
            .unwrap()
            .0
            .refused
            .is_some());
    }
}

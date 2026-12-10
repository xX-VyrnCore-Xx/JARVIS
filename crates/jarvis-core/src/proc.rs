//! Running a program for the owner (ADR-036). A request is checked completely (program, arguments,
//! working folder) and the exact command is put in front of the owner as an approval. Only the owner's
//! grant starts it, once, and the checks run again first. On Windows it runs in an AppContainer with no
//! capabilities (no network), with its own environment and `TEMP`; the folder grants are removed when it
//! ends. The audit keeps the command and the outcome, never the output; the output goes to a result file
//! the owner reads through `proc.result`.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::approval::Pending;
use jarvis_tools::proc::{self, Checked, ProcEnv};
use serde_json::{json, Value};
use std::path::PathBuf;

pub(crate) const PREFIX: &str = "core.proc.";
const KEEP_RESULTS_MS: i64 = 24 * 3_600_000;
#[cfg(windows)]
const MAX_OUT: usize = 64 * 1024;
const SUMMARY_MAX: usize = 300;

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

impl Core {
    fn runs_dir(&self) -> PathBuf {
        self.data_dir.join("runs")
    }

    /// Ask to run a program. Everything is checked now; nothing starts before the owner grants.
    pub fn proc_request(&self, v: &Value) -> Result<Value, JarvisError> {
        self.admit()?;
        let tools = self.tools()?;
        let req = proc::parse(v).map_err(invalid)?;
        let shown = format!("{} {}", req.program, req.args.join(" "));
        let checked = proc::check(&tools.roots, &ProcEnv::from_os(), &req).map_err(|why| {
            self.audit_tool("shell.run", &shown, "refused", "PERMISSION_DENIED");
            denied(why)
        })?;
        let summary = proc::describe(&checked);
        if summary.chars().count() > SUMMARY_MAX {
            return Err(invalid(
                "the command is too long to be shown to you in full, so it cannot be approved",
            ));
        }
        let target = proc::target_json(&req);
        let id = self.ask_core(&format!("{PREFIX}run"), &target, &summary)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    /// What a run produced, once the owner granted it. The output is data from outside the core.
    pub fn proc_result(&self, approval: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        if approval.is_empty()
            || approval.len() > 64
            || !approval
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(invalid("not an approval id"));
        }
        let text = std::fs::read_to_string(self.runs_dir().join(format!("{approval}.json")))
            .map_err(|_| invalid("there is no result for that approval"))?;
        let mut v: Value = serde_json::from_str(&text).map_err(|_| invalid("unreadable result"))?;
        v["untrusted"] = json!(true);
        Ok(v)
    }

    /// Run an approved command. Called by the approval flow after the grant is consumed.
    pub(crate) fn run_proc(&self, p: &Pending, t: &Value) -> Result<(), JarvisError> {
        let tools = self.tools()?;
        let req = proc::parse(t).map_err(invalid)?;
        let shown = format!("{} {}", req.program, req.args.join(" "));
        let outcome = proc::check(&tools.roots, &ProcEnv::from_os(), &req)
            .map_err(denied)
            .and_then(|c| self.execute(&p.id, &c));
        let (result, record) = match &outcome {
            Ok(v) => (v.clone(), ("allowed", "OK".to_string())),
            Err(e) => (
                json!({"state": "failed", "error": e.message}),
                ("failed", e.code.as_str().to_string()),
            ),
        };
        self.audit_tool("shell.run", &shown, record.0, &record.1);
        self.store_result(&p.id, &result);
        outcome.map(|_| ())
    }

    pub(crate) fn store_result(&self, id: &str, v: &Value) {
        let dir = self.runs_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let now = std::time::SystemTime::now();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|d| d.as_millis() as i64 > KEEP_RESULTS_MS);
            if old && e.path().extension().is_some_and(|x| x == "json") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let _ = std::fs::write(dir.join(format!("{id}.json")), v.to_string());
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn execute(&self, _id: &str, _c: &Checked) -> Result<Value, JarvisError> {
        Err(invalid(
            "programs run only on Windows and macOS (ADR-034, ADR-042); nothing was started",
        ))
    }

    /// macOS (ADR-042): a runner inside the App Sandbox works on a copy of the folder. Nothing starts unless
    /// the runner's signature carries the sandbox entitlement.
    #[cfg(target_os = "macos")]
    fn execute(&self, _id: &str, c: &Checked) -> Result<Value, JarvisError> {
        use jarvis_runner::stream::Limits;
        use jarvis_runner::{client::run_via, user_process_count, Job};
        let unavailable = |m: String| JarvisError::new(ErrorCode::CapabilityUnavailable, m);
        let runner = mac_runner::locate().map_err(unavailable)?;
        mac_runner::require_sandbox(&runner).map_err(unavailable)?;
        let max_procs = user_process_count().map(|n| n + 64).ok_or_else(|| {
            unavailable("the process limit could not be worked out, so nothing was started".into())
        })?;
        let job = Job {
            program: c.program.to_string_lossy().into_owned(),
            args: c.args.clone(),
            timeout_s: c.timeout.as_secs(),
            write: c.write,
            max_procs,
        };
        let done = run_via(&runner, &c.cwd, &job, &Limits::default(), &|n| {
            !jarvis_tools::files::is_locked_name(n)
        })
        .map_err(|e| unavailable(format!("the program could not be run safely: {e}")))?;
        let o = done.outcome;
        Ok(json!({
            "state": "done",
            "status": o.status,
            "timed_out": o.timed_out,
            "stdout": o.stdout,
            "stderr": o.stderr,
            "ms": o.ms,
            "changes_applied": done.applied,
        }))
    }

    #[cfg(windows)]
    fn execute(&self, id: &str, c: &Checked) -> Result<Value, JarvisError> {
        use jarvis_winsandbox::{run_isolated, IsolatedRun, Limits};
        use sha2::{Digest, Sha256};
        // One container per install: the name comes from where the data lives.
        let tag: String = Sha256::digest(self.data_dir.to_string_lossy().as_bytes())
            .iter()
            .take(6)
            .map(|b| format!("{b:02x}"))
            .collect();
        let temp = self.runs_dir().join(format!("tmp-{id}"));
        let env = proc::minimal_env(&ProcEnv::from_os(), &temp);
        let t0 = std::time::Instant::now();
        let out = run_isolated(&IsolatedRun {
            profile: &format!("jarvis.shell.{tag}"),
            program: &c.program,
            args: &c.args,
            cwd: &c.cwd,
            write: c.write,
            temp: &temp,
            env: &env,
            limits: Limits {
                max_processes: 16,
                process_memory_bytes: 1 << 30,
            },
            timeout: c.timeout,
            max_out: MAX_OUT,
        })
        .map_err(|e| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                format!("the program could not be run safely: {e}"),
            )
        })?;
        Ok(json!({
            "state": "done",
            "status": out.status,
            "timed_out": out.timed_out,
            "stdout": String::from_utf8_lossy(&out.stdout),
            "stderr": String::from_utf8_lossy(&out.stderr),
            "ms": t0.elapsed().as_millis() as u64,
        }))
    }
}

/// Where the macOS runner is and whether it is sandboxed.
#[cfg(target_os = "macos")]
mod mac_runner {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// `JARVIS_RUNNER` (tests, and a runner kept elsewhere) or the app's own `Helpers` folder. Whatever the
    /// path, `require_sandbox` decides whether it may be used, so a different runner cannot weaken anything.
    pub fn locate() -> Result<PathBuf, String> {
        let p = match std::env::var_os("JARVIS_RUNNER").filter(|v| !v.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => {
                let exe = std::env::current_exe().map_err(|e| format!("no own path: {e}"))?;
                let dir = exe.parent().ok_or("no own folder")?;
                dir.join("../Helpers/JarvisRunner.app/Contents/MacOS/jarvis-runner")
            }
        };
        if p.is_file() {
            Ok(p)
        } else {
            Err("the program runner is not installed, so nothing was started".into())
        }
    }

    /// The runner must carry the App Sandbox entitlement and a valid signature, read from the signature
    /// itself before every run. No entitlement, no run.
    pub fn require_sandbox(runner: &Path) -> Result<(), String> {
        let out = Command::new("/usr/bin/codesign")
            .args(["-d", "--entitlements", "-"])
            .arg(runner)
            .output()
            .map_err(|e| format!("the runner's signature could not be read: {e}"))?;
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if !text.contains("com.apple.security.app-sandbox") {
            return Err("the program runner is not sandboxed, so nothing was started".into());
        }
        let ok = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(runner)
            .status()
            .is_ok_and(|s| s.success());
        if ok {
            Ok(())
        } else {
            Err("the program runner's signature is not valid, so nothing was started".into())
        }
    }
}

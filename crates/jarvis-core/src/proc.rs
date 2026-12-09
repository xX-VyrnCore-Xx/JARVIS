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

    #[cfg(not(windows))]
    fn execute(&self, _id: &str, _c: &Checked) -> Result<Value, JarvisError> {
        Err(invalid(
            "programs run only on Windows (ADR-034); nothing was started",
        ))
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

//! The core's side of the runner (ADR-042): pack the granted folder, start the runner, read what comes
//! back, and put the allowed changes into the real folder. It does not know about the sandbox; the
//! caller (the core, on macOS) checks that the runner is sandboxed before calling.

use crate::protocol::{read_outcome, write_job};
use crate::run::{Job, Outcome};
use crate::stream::{apply_changes, pack_dir, read_entries, write_end, write_entry, Entry, Limits};
use std::io::{BufReader, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

#[derive(Debug)]
pub struct Done {
    pub outcome: Outcome,
    /// How many changed files and folders were put into the folder (0 unless `write` was approved).
    pub applied: usize,
}

/// Run `job` on a copy of `cwd`. A run without `job.write` never changes `cwd`.
pub fn run_via(
    runner: &Path,
    cwd: &Path,
    job: &Job,
    lim: &Limits,
    name_ok: &dyn Fn(&str) -> bool,
) -> Result<Done, String> {
    let entries = pack_dir(cwd, lim).map_err(|e| format!("the folder cannot be copied: {e}"))?;
    let mut child = Command::new(runner)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("the runner could not be started: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no input pipe")?;
    let stdout = child.stdout.take().ok_or("no output pipe")?;
    let job_copy = job.clone();
    // Writing and reading happen on their own threads so a big folder cannot deadlock the pipes.
    let writer = std::thread::spawn(move || -> Result<(), String> {
        write_job(&mut stdin, &job_copy).map_err(|e| e.to_string())?;
        for e in &entries {
            write_entry(&mut stdin, e).map_err(|e| e.to_string())?;
        }
        write_end(&mut stdin).map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())
    });
    let (tx, rx) = mpsc::channel();
    let limits = *lim;
    std::thread::spawn(move || {
        let mut r = BufReader::new(stdout);
        let res = read_outcome(&mut r)
            .map_err(|e| e.to_string())
            .and_then(|o| {
                let ch = read_entries(&mut r, &limits).map_err(|e| e.to_string())?;
                Ok((o, ch))
            });
        let _ = tx.send(res);
    });
    let wait = Duration::from_secs(job.timeout_s + 20);
    let got: Result<(Outcome, Vec<Entry>), String> = match rx.recv_timeout(wait) {
        Ok(r) => r,
        Err(_) => Err("the runner did not answer in time".into()),
    };
    let _ = child.kill();
    let _ = child.wait();
    let _ = writer.join();
    let (outcome, changes) = got?;
    if let Some(why) = &outcome.refused {
        return Err(why.clone());
    }
    let applied = if job.write {
        apply_changes(cwd, &changes, lim, name_ok)
            .map_err(|e| format!("the changes were not applied: {e}"))?
    } else {
        0
    };
    Ok(Done { outcome, applied })
}

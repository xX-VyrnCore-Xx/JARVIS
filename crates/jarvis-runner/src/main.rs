//! `jarvis-runner`: reads a job and a folder on stdin, runs the job in its own container folder and
//! writes the outcome and the changes on stdout (ADR-042). It does nothing else and takes no arguments.

#[cfg(not(unix))]
fn main() {}

#[cfg(unix)]
mod unix_main {
    use jarvis_runner::protocol::{read_job, write_outcome};
    use jarvis_runner::stream::{read_entries, write_end, write_entry, Limits};
    use jarvis_runner::{run_job, Outcome};
    use std::io::{stdin, stdout, BufReader, BufWriter, Write};
    use std::path::PathBuf;

    fn fail(why: &str) -> ! {
        // The reason goes to stdout as a refused outcome so the core can show it; the exit code is non-zero.
        let o = Outcome {
            status: None,
            timed_out: false,
            stdout: String::new(),
            stderr: String::new(),
            ms: 0,
            refused: Some(why.to_string()),
        };
        let mut out = BufWriter::new(stdout().lock());
        let _ = write_outcome(&mut out, &o);
        let _ = write_end(&mut out);
        let _ = out.flush();
        std::process::exit(3);
    }

    pub fn main() {
        let lim = Limits::default();
        let mut input = BufReader::new(stdin().lock());
        let job = match read_job(&mut input) {
            Ok(j) => j,
            Err(e) => fail(&format!("the job could not be read: {e}")),
        };
        let entries = match read_entries(&mut input, &lim) {
            Ok(e) => e,
            Err(e) => fail(&format!("the folder could not be read: {e}")),
        };
        // The container folder is HOME inside the sandbox; a run gets its own subfolder, removed afterwards.
        let home = match std::env::var_os("HOME") {
            Some(h) if !h.is_empty() => PathBuf::from(h),
            _ => fail("no home folder to work in"),
        };
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let base = home.join(format!("run-{}-{nanos}", std::process::id()));
        let result = run_job(&base, &job, &entries, &lim);
        let _ = std::fs::remove_dir_all(&base);
        match result {
            Ok((outcome, changes)) => {
                let mut out = BufWriter::new(stdout().lock());
                if write_outcome(&mut out, &outcome).is_err() {
                    std::process::exit(4);
                }
                for c in &changes {
                    if write_entry(&mut out, c).is_err() {
                        std::process::exit(4);
                    }
                }
                if write_end(&mut out).is_err() || out.flush().is_err() {
                    std::process::exit(4);
                }
            }
            Err(e) => fail(&format!("the run failed: {e}")),
        }
    }
}

#[cfg(unix)]
fn main() {
    unix_main::main();
}

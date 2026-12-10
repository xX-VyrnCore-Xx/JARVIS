#![cfg(unix)]
//! The real `jarvis-runner` binary, end to end over its pipes (unsandboxed here; the sandbox is proven
//! by the macOS CI job).

use jarvis_runner::protocol::{read_outcome, write_job};
use jarvis_runner::stream::{read_entries, write_end, write_entry, Entry, Kind, Limits};
use jarvis_runner::{user_process_count, Job};
use std::io::Write;
use std::process::{Command, Stdio};

fn run(job: &Job, entries: &[Entry]) -> (jarvis_runner::Outcome, Vec<Entry>, i32) {
    let home = std::env::temp_dir().join(format!(
        "jarvis-runner-bin-{}-{}",
        std::process::id(),
        job.args.len()
    ));
    std::fs::create_dir_all(&home).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-runner"))
        .env("HOME", &home)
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
    let o = read_outcome(&mut out).unwrap();
    let ch = read_entries(&mut out, &Limits::default()).unwrap();
    let code = child.wait().unwrap().code().unwrap();
    // The run's own folder is gone afterwards.
    let left: Vec<_> = std::fs::read_dir(&home).unwrap().collect();
    assert!(
        left.is_empty(),
        "the runner must clean up after itself: {left:?}"
    );
    (o, ch, code)
}

#[test]
fn the_binary_runs_a_job_and_returns_outcome_and_changes() {
    let es = [Entry {
        path: "a.txt".into(),
        kind: Kind::File,
        mode: 0o644,
        data: b"hello".to_vec(),
    }];
    let job = Job {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "cat a.txt; echo more > b.txt".into()],
        timeout_s: 10,
        write: true,
        max_procs: user_process_count().unwrap() + 64,
    };
    let (o, ch, code) = run(&job, &es);
    assert_eq!(code, 0);
    assert_eq!(o.status, Some(0));
    assert_eq!(o.stdout, "hello");
    assert!(ch.iter().any(|e| e.path == "b.txt" && e.data == b"more\n"));
}

#[test]
fn a_refused_program_gives_a_reason_and_no_changes() {
    let job = Job {
        program: "/tmp/not-allowed".into(),
        args: vec![],
        timeout_s: 5,
        write: true,
        max_procs: user_process_count().unwrap() + 64,
    };
    let (o, ch, _) = run(&job, &[]);
    assert!(o.refused.is_some());
    assert!(ch.is_empty());
}

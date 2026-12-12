//! Dot's inbox (ADR-044, slice 1): notes are text only, limited, listed newest first and dismissed by the owner.
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jdot-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::canonicalize(&d).unwrap()
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

#[test]
fn notes_are_listed_newest_first_and_dismissed_by_the_owner() {
    let core = start(&tmp("list"));
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
    let a = core
        .dot_note("note", "First", "one\ntwo", &["calendar"])
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let b = core.dot_note("reminder", "Second", "", &[]).unwrap();
    let list = core.dot_inbox().unwrap();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0]["id"], b);
    assert_eq!(list[1]["id"], a);
    assert_eq!(list[1]["body"], "one\ntwo");
    assert_eq!(list[1]["sources"][0], "calendar");
    core.dot_dismiss(&b).unwrap();
    let after = core.dot_inbox().unwrap();
    assert_eq!(after.as_array().unwrap().len(), 1);
    assert_eq!(after[0]["id"], a);
}

#[test]
fn text_that_could_carry_markup_or_overflow_is_refused() {
    let core = start(&tmp("bad"));
    assert!(core.dot_note("action", "x", "", &[]).is_err());
    assert!(core.dot_note("note", "", "", &[]).is_err());
    assert!(core.dot_note("note", "a\nb", "", &[]).is_err());
    assert!(core.dot_note("note", &"x".repeat(121), "", &[]).is_err());
    assert!(core.dot_note("note", "ok", &"x".repeat(601), &[]).is_err());
    assert!(core.dot_note("note", "ok", "bell\u{7}", &[]).is_err());
    assert!(core
        .dot_note("note", "ok", "", &["a", "b", "c", "d", "e", "f"])
        .is_err());
    assert!(core.dot_note("note", "ok", "", &["bad\nsource"]).is_err());
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
}

#[test]
fn the_inbox_holds_at_most_200_waiting_notes() {
    let core = start(&tmp("full"));
    let mut first = String::new();
    for i in 0..200 {
        let id = core.dot_note("note", &format!("n{i}"), "", &[]).unwrap();
        if i == 0 {
            first = id;
        }
    }
    assert!(core.dot_note("note", "one too many", "", &[]).is_err());
    core.dot_dismiss(&first).unwrap();
    assert!(core.dot_note("note", "fits now", "", &[]).is_ok());
}

#[test]
fn a_due_reminder_is_announced_once_and_a_future_one_is_not() {
    let core = start(&tmp("remind"));
    let now = jarvis_contracts::now_unix_ms();
    core.test_insert_reminder("rem-past", now - 1_000, "Call Ann");
    core.test_insert_reminder("rem-later", now + 3_600_000, "Later");
    let list = core.dot_inbox().unwrap();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["kind"], "reminder");
    assert_eq!(list[0]["title"], "Call Ann");
    assert_eq!(list[0]["sources"][0], "reminders");
    // Reading again does not announce it a second time, even after the note is dismissed.
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 1);
    core.dot_dismiss(list[0]["id"].as_str().unwrap()).unwrap();
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
}

#[test]
fn a_done_reminder_is_not_announced_and_a_full_inbox_keeps_it_for_later() {
    let core = start(&tmp("remind2"));
    let now = jarvis_contracts::now_unix_ms();
    core.test_insert_reminder("rem-done", now - 1_000, "Already done");
    core.reminder_done("rem-done").unwrap();
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 0);
    let mut first = String::new();
    for i in 0..200 {
        let id = core.dot_note("note", &format!("n{i}"), "", &[]).unwrap();
        if i == 0 {
            first = id;
        }
    }
    core.test_insert_reminder("rem-wait", now - 1_000, "Waits");
    assert_eq!(core.dot_inbox().unwrap().as_array().unwrap().len(), 50); // the view shows 50
    core.dot_dismiss(&first).unwrap();
    let titles: Vec<String> = core
        .dot_inbox()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["title"].as_str().unwrap().to_string())
        .collect();
    assert!(titles.contains(&"Waits".to_string()));
}

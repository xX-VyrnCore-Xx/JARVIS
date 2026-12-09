//! The client of the screen helper (ADR-039): what it does with a helper that answers, hangs, floods or lies.
//! The helper is a shell script here; the real one is tested on Windows in `jarvis-winui`.
#![cfg(unix)]
use jarvis_core::uia::UiaHelper;
use jarvis_tools::ui::Ui;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn script(tag: &str, body: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("juh-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("helper.sh");
    std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    f
}

#[test]
fn a_helper_that_answers_is_decoded() {
    let h = UiaHelper::new(script(
        "ok",
        r#"read line
case "$line" in
  *windows*) echo '{"ok":true,"windows":[{"id":"42","title":"Doc","program":"notepad","pid":7}]}';;
  *) echo "{\"ok\":true,\"elements\":[{\"id\":\"e1\",\"control\":\"edit\",\"name\":\"N\",\"text\":\"hi\",\"enabled\":true,\"focused\":false,\"offscreen\":false,\"password\":false,\"empty\":false,\"depth\":0}]} // $line";;
esac"#,
    ));
    let w = h.windows().unwrap();
    assert_eq!(
        (w[0].id.as_str(), w[0].program.as_str(), w[0].pid),
        ("42", "notepad", 7)
    );
    // The request reached the helper as one JSON line naming the window; the trailing text is not JSON,
    // so this answer is refused: a helper cannot smuggle anything past the decoder.
    assert!(h.tree("42").is_err());
}

#[test]
fn a_tree_answer_is_decoded_and_flags_keep_their_safe_defaults() {
    let h = UiaHelper::new(script(
        "tree",
        r#"read line
echo '{"ok":true,"elements":[{"id":"e1","control":"edit","name":"N","text":"hi","enabled":true,"offscreen":false,"empty":false,"depth":0}]}'"#,
    ));
    let e = h.tree("42").unwrap();
    assert_eq!(e[0].text.as_deref(), Some("hi"));
    assert!(
        e[0].password,
        "a missing password flag means: treat it as a password field"
    );
}

#[test]
fn a_helper_that_hangs_is_stopped_at_the_deadline() {
    let h = UiaHelper::with_timeout(script("hang", "sleep 30"), Duration::from_millis(500));
    let t = Instant::now();
    assert!(h.windows().is_err());
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
}

#[test]
fn a_flood_a_lie_a_failure_or_a_missing_helper_is_a_plain_error() {
    let flood = UiaHelper::new(script("flood", "head -c 5000000 /dev/zero | tr '\\0' 'a'"));
    assert!(flood.windows().is_err());
    for (tag, body) in [
        ("garbage", "echo nonsense"),
        (
            "notok",
            "echo '{\"ok\":false,\"error\":\"COM 0x80004005 C:\\\\secret\"}'",
        ),
        ("silent", "exit 3"),
    ] {
        let e = UiaHelper::new(script(tag, body)).windows().unwrap_err();
        assert!(!e.contains("secret") && !e.contains("0x8000"), "{tag}: {e}");
    }
    assert!(UiaHelper::new(PathBuf::from("/nonexistent/jarvis-uia"))
        .windows()
        .is_err());
}

#[test]
fn an_action_reaches_the_helper_with_the_control_it_was_planned_for_and_its_answer_is_checked() {
    use jarvis_tools::ui::{Action, Element};
    let dir = std::env::temp_dir().join(format!("juh-{}-act", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("line.txt");
    let ok = UiaHelper::new(script(
        "actok",
        &format!(
            "read line\necho \"$line\" > {}\necho '{{\"ok\":true}}'",
            log.display()
        ),
    ));
    let e = Element {
        id: "e2".into(),
        control: "edit".into(),
        name: "Name".into(),
        ..Element::default()
    };
    let a = Action::Type {
        element: "e2".into(),
        text: "hi".into(),
    };
    ok.act("42", &a, Some(&e)).unwrap();
    let sent = std::fs::read_to_string(&log).unwrap();
    for part in [
        "\"op\":\"act\"",
        "\"window\":\"42\"",
        "\"kind\":\"type\"",
        "\"control\":\"edit\"",
        "\"name\":\"Name\"",
        "\"text\":\"hi\"",
    ] {
        assert!(sent.contains(part), "{part} in {sent}");
    }
    // An element action without the planned control is not sent at all.
    assert!(ok.act("42", &a, None).is_err());
    // A refusal, garbage or a hang from the helper is an error.
    for (tag, body) in [
        ("actno", "echo '{\"ok\":false,\"error\":\"no\"}'"),
        ("actgarbage", "echo nonsense"),
        ("actsilent", "exit 3"),
    ] {
        assert!(
            UiaHelper::new(script(tag, body))
                .act("42", &a, Some(&e))
                .is_err(),
            "{tag}"
        );
    }
}

#[test]
fn the_owners_idle_time_is_read_from_the_helper_and_an_unreadable_answer_means_unknown() {
    let ok = UiaHelper::new(script(
        "idleok",
        "read line\necho '{\"ok\":true,\"idle_ms\":1234}'",
    ));
    assert_eq!(ok.owner_idle_ms(), Some(1234));
    for (tag, body) in [
        ("idlebad", "echo nonsense"),
        ("idleno", "echo '{\"ok\":false}'"),
        ("idlesilent", "exit 3"),
    ] {
        assert_eq!(
            UiaHelper::new(script(tag, body)).owner_idle_ms(),
            None,
            "{tag}"
        );
    }
}

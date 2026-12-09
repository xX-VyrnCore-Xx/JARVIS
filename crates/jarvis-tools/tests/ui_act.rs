//! Acting on windows (ADR-039, slice 8b-1): the policy checks that never reach Windows, against a fake.
use jarvis_tools::ui::{
    decode_ack, decode_request, encode_ack, encode_request, perform, plan_action, Action, Element,
    Request, Ui, Window,
};
use std::sync::Mutex;

fn win(id: &str, program: &str, title: &str, pid: u32) -> Window {
    Window {
        id: id.into(),
        title: title.into(),
        program: program.into(),
        pid,
    }
}
fn el(id: &str, control: &str, name: &str) -> Element {
    Element {
        id: id.into(),
        control: control.into(),
        name: name.into(),
        enabled: true,
        ..Element::default()
    }
}

struct Fake {
    wins: Vec<Window>,
    tree: Vec<Element>,
    done: Mutex<Vec<String>>,
}
impl Fake {
    fn new(tree: Vec<Element>) -> Self {
        Fake {
            wins: vec![
                win("1", "notepad", "notes.txt - Notepad", 10),
                win("2", "jarvis-desktop", "JARVIS", 14),
                win("3", "keepassxc", "Vault", 15),
            ],
            tree,
            done: Mutex::new(vec![]),
        }
    }
}
impl Ui for Fake {
    fn windows(&self) -> Result<Vec<Window>, String> {
        Ok(self.wins.clone())
    }
    fn tree(&self, _w: &str) -> Result<Vec<Element>, String> {
        Ok(self.tree.clone())
    }
    fn act(&self, w: &str, a: &Action, _e: Option<&Element>) -> Result<(), String> {
        self.done.lock().unwrap().push(format!("{w} {a:?}"));
        Ok(())
    }
}

fn ui() -> Fake {
    let mut pw = el("e5", "edit", "Password");
    pw.password = true;
    let mut secret = el("e6", "edit", "API token");
    secret.text = Some(String::new());
    let mut off = el("e7", "button", "Hidden");
    off.offscreen = true;
    let mut dis = el("e8", "button", "Disabled");
    dis.enabled = false;
    Fake::new(vec![
        el("e1", "button", "Save"),
        el("e2", "edit", "Name"),
        el("e3", "button", "Delete all files"),
        el("e4", "text", "Just a label"),
        pw,
        secret,
        off,
        dis,
        el("e9", "unknown thing", "Odd"),
    ])
}

fn inv(w: &str, e: &str) -> Action {
    let _ = w;
    Action::Invoke { element: e.into() }
}

#[test]
fn a_button_press_is_planned_and_performed_only_after_the_plan_is_checked_again() {
    let f = ui();
    let p = plan_action(&f, "1", &inv("1", "e1"), 99, &[]).unwrap();
    assert!(
        p.summary.contains("notepad") && p.summary.contains("Save"),
        "{}",
        p.summary
    );
    assert!(p.summary.chars().count() <= 300);
    assert!(!p.destructive);
    assert!(f.done.lock().unwrap().is_empty(), "planning does nothing");
    perform(&f, &p, 99, &[]).unwrap();
    assert_eq!(f.done.lock().unwrap().len(), 1);
}

#[test]
fn if_the_window_or_control_changed_after_the_owner_approved_the_action_is_refused() {
    let f = ui();
    let p = plan_action(&f, "1", &inv("1", "e1"), 99, &[]).unwrap();
    // The same id now names another button.
    let mut g = ui();
    g.tree[0] = el("e1", "button", "Close without saving");
    assert!(perform(&g, &p, 99, &[]).is_err());
    assert!(g.done.lock().unwrap().is_empty());
    // The window is now another program.
    let mut h = ui();
    h.wins[0] = win("1", "calc", "Calculator", 10);
    assert!(perform(&h, &p, 99, &[]).is_err());
    assert!(h.done.lock().unwrap().is_empty());
}

#[test]
fn a_change_of_focus_or_typed_text_does_not_count_as_a_changed_control() {
    let f = ui();
    let p = plan_action(&f, "1", &inv("1", "e1"), 99, &[]).unwrap();
    let mut g = ui();
    g.tree[0].focused = true;
    g.tree[1].text = Some("someone typed here".into());
    perform(&g, &p, 99, &[]).unwrap();
    assert_eq!(g.done.lock().unwrap().len(), 1);
}

#[test]
fn jarvis_itself_and_listed_programs_are_never_acted_on() {
    let f = ui();
    for w in ["2", "3"] {
        assert!(plan_action(&f, w, &inv(w, "e1"), 99, &[]).is_err(), "{w}");
    }
    // By process id, whatever the program is called.
    assert!(plan_action(&f, "1", &inv("1", "e1"), 10, &[]).is_err());
    // The owner's own list.
    assert!(plan_action(&f, "1", &inv("1", "e1"), 99, &["notepad".into()]).is_err());
    assert!(f.done.lock().unwrap().is_empty());
}

#[test]
fn only_a_control_the_core_listed_and_can_classify_can_be_pressed() {
    let f = ui();
    for bad in ["e4", "e7", "e8", "e9", "e99", "../x", ""] {
        assert!(
            plan_action(&f, "1", &inv("1", bad), 99, &[]).is_err(),
            "{bad}"
        );
    }
    assert!(plan_action(&f, "0x1", &inv("1", "e1"), 99, &[]).is_err());
}

#[test]
fn a_destructive_looking_control_is_marked_in_plain_words_but_not_refused() {
    let f = ui();
    let p = plan_action(&f, "1", &inv("1", "e3"), 99, &[]).unwrap();
    assert!(p.destructive);
    assert!(
        p.summary.to_lowercase().contains("destructive"),
        "{}",
        p.summary
    );
    // A word inside another word is not a match.
    let mut g = ui();
    g.tree[0] = el("e1", "button", "Payload viewer");
    assert!(
        !plan_action(&g, "1", &inv("1", "e1"), 99, &[])
            .unwrap()
            .destructive
    );
}

#[test]
fn typing_goes_only_into_an_ordinary_edit_box_never_a_password_or_a_secret_named_one() {
    let f = ui();
    let t = |e: &str, text: &str| Action::Type {
        element: e.into(),
        text: text.into(),
    };
    assert!(plan_action(&f, "1", &t("e2", "Ada"), 99, &[]).is_ok());
    for bad in ["e1", "e4", "e5", "e6", "e7", "e8", "e9"] {
        assert!(
            plan_action(&f, "1", &t(bad, "x"), 99, &[]).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn typed_text_is_capped_clean_and_shown_in_the_summary() {
    let f = ui();
    let t = |s: &str| Action::Type {
        element: "e2".into(),
        text: s.into(),
    };
    assert!(plan_action(&f, "1", &t(&"a".repeat(2000)), 99, &[]).is_ok());
    assert!(plan_action(&f, "1", &t(&"a".repeat(2001)), 99, &[]).is_err());
    assert!(plan_action(&f, "1", &t("a\u{0}b"), 99, &[]).is_err());
    assert!(plan_action(&f, "1", &t(""), 99, &[]).is_err());
    let p = plan_action(&f, "1", &t("hello ada"), 99, &[]).unwrap();
    assert!(p.summary.contains("hello ada"), "{}", p.summary);
    let long = plan_action(&f, "1", &t(&"x".repeat(1500)), 99, &[]).unwrap();
    assert!(long.summary.chars().count() <= 300);
    assert!(
        long.summary.contains("1500"),
        "the real length is told: {}",
        long.summary
    );
}

#[test]
fn only_keys_from_the_fixed_list_can_be_sent() {
    let f = ui();
    let k = |s: &str| Action::Key { keys: s.into() };
    for ok in [
        "Enter", "tab", "ESC", "Ctrl+C", "ctrl+v", "Ctrl+S", "Down", "Ctrl+Z",
    ] {
        assert!(plan_action(&f, "1", &k(ok), 99, &[]).is_ok(), "{ok}");
    }
    for bad in [
        "Alt+F4",
        "Win+R",
        "Ctrl+Alt+Del",
        "Ctrl+W",
        "F4",
        "a",
        "Ctrl+Shift+Esc",
        "",
        "Enter Enter",
    ] {
        assert!(plan_action(&f, "1", &k(bad), 99, &[]).is_err(), "{bad}");
    }
}

#[test]
fn the_wire_carries_actions_with_the_same_limits() {
    let a = Request::Act {
        window: "1".into(),
        action: Action::Type {
            element: "e2".into(),
            text: "hi \"there\"".into(),
        },
        control: "edit".into(),
        name: "Name".into(),
    };
    assert_eq!(decode_request(&encode_request(&a)).unwrap(), a);
    let k = Request::Act {
        window: "1".into(),
        action: Action::Key {
            keys: "Ctrl+C".into(),
        },
        control: String::new(),
        name: String::new(),
    };
    assert_eq!(decode_request(&encode_request(&k)).unwrap(), k);
    // The helper end refuses what the core would refuse.
    for bad in [
        r#"{"op":"act","window":"1","kind":"key","keys":"Alt+F4"}"#,
        r#"{"op":"act","window":"abc","kind":"invoke","element":"e1"}"#,
        r#"{"op":"act","window":"1","kind":"invoke","element":"../x"}"#,
        r#"{"op":"act","window":"1","kind":"type","element":"e1","text":""}"#,
        r#"{"op":"act","window":"1","kind":"fly"}"#,
        // An element action must say which control it was planned for.
        r#"{"op":"act","window":"1","kind":"invoke","element":"e1"}"#,
        r#"{"op":"act","window":"1","kind":"type","element":"e1","text":"x","control":"","name":"n"}"#,
    ] {
        assert!(decode_request(bad).is_err(), "{bad}");
    }
    assert!(decode_ack(&encode_ack(Ok(()))).is_ok());
    assert!(decode_ack(&encode_ack(Err("gone"))).is_err());
    assert!(decode_ack("garbage").is_err());
}

#[test]
fn test_ui_frame_001_the_frame_request_round_trips_and_is_bounded() {
    let f = Request::Frame {
        window: "123".into(),
        ms: 5_000,
    };
    assert_eq!(decode_request(&encode_request(&f)).unwrap(), f);
    // The frame lasts at most a minute on its own, and never zero; the window is a number.
    for bad in [
        r#"{"op":"frame","window":"1","ms":0}"#,
        r#"{"op":"frame","window":"1","ms":60001}"#,
        r#"{"op":"frame","window":"1"}"#,
        r#"{"op":"frame","window":"x","ms":100}"#,
        r#"{"op":"frame","window":"1","ms":-5}"#,
    ] {
        assert!(decode_request(bad).is_err(), "{bad}");
    }
    assert!(decode_request(r#"{"op":"frame","window":"1","ms":60000}"#).is_ok());
}

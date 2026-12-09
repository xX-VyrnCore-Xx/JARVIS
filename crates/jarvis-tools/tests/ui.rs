//! Looking at windows (ADR-039, slice 8a): the policy against a fake UI Automation.
use jarvis_tools::ui::{
    look, outline, refusal, visible_windows, windows, Element, Ui, Window, MAX_ELEMENTS,
    MAX_OUTLINE,
};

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
}
impl Ui for Fake {
    fn windows(&self) -> Result<Vec<Window>, String> {
        Ok(self.wins.clone())
    }
    fn tree(&self, _w: &str) -> Result<Vec<Element>, String> {
        Ok(self.tree.clone())
    }
}

#[test]
fn password_managers_security_windows_remote_clients_and_jarvis_are_never_listed_or_looked_at() {
    let all = vec![
        win("1", "notepad", "notes.txt - Notepad", 10),
        win("2", "KeePassXC", "Database", 11),
        win("3", "consent", "User Account Control", 12),
        win("4", "anydesk", "AnyDesk", 13),
        win("5", "jarvis-desktop", "JARVIS", 14),
        win("6", "somethingelse", "Mine", 99),
        win("7", "winlogon", "", 15),
        win("8", "calc", "Calculator", 16),
    ];
    let shown = visible_windows(all.clone(), 99, &[]);
    let names: Vec<&str> = shown.iter().map(|w| w.program.as_str()).collect();
    assert_eq!(
        names,
        ["notepad", "calc"],
        "own process id, listed programs and a window with no handle all hidden"
    );
    for w in &all[1..5] {
        assert!(refusal(w, 99, &[]).is_some(), "{}", w.program);
    }
    // The owner's own additions count too, in any letter case.
    let extra = vec!["Calc".to_string()];
    assert!(refusal(&all[7], 99, &extra).is_some());
    let ui = Fake {
        wins: all,
        tree: vec![el("e1", "button", "OK")],
    };
    for id in ["2", "3", "4", "5", "6"] {
        assert!(look(&ui, id, 99, &[]).is_err(), "{id}");
    }
    assert!(look(&ui, "1", 99, &[]).is_ok());
}

#[test]
fn a_window_the_core_did_not_list_cannot_be_looked_at() {
    let ui = Fake {
        wins: vec![win("1", "notepad", "n", 10)],
        tree: vec![],
    };
    assert!(look(&ui, "0x1234", 99, &[]).is_err());
    assert!(look(&ui, "", 99, &[]).is_err());
    assert!(windows(&ui, 99, &[]).unwrap().contains("notepad"));
}

#[test]
fn a_password_field_never_shows_its_value_and_hidden_things_are_dropped() {
    let mut pw = el("e2", "edit", "Password");
    pw.password = true;
    pw.text = Some("hunter2".into());
    let mut name = el("e3", "edit", "Name");
    name.text = Some("Ada".into());
    let mut off = el("e4", "button", "Hidden below");
    off.offscreen = true;
    let mut zero = el("e5", "button", "Zero size");
    zero.empty = true;
    let mut dis = el("e6", "button", "Send");
    dis.enabled = false;
    let mut foc = el("e7", "edit", "Search");
    foc.focused = true;
    let bad_id = el("../../x", "button", "Bad id");
    let t = outline(&[
        el("e1", "window", "Form"),
        pw,
        name,
        off,
        zero,
        dis,
        foc,
        bad_id,
    ]);
    assert!(t.contains("e2 edit \"Password\" = [password field]"), "{t}");
    assert!(!t.contains("hunter2"));
    assert!(t.contains("e3 edit \"Name\" = \"Ada\""));
    for gone in ["Hidden below", "Zero size", "Bad id"] {
        assert!(!t.contains(gone), "{gone}");
    }
    assert!(
        t.contains("e6 button \"Send\" [disabled]") && t.contains("e7 edit \"Search\" [focused]")
    );
}

#[test]
fn a_text_box_that_is_named_like_a_secret_is_hidden_even_when_not_flagged() {
    let mk = |name: &str| {
        let mut e = el("e1", "edit", name);
        e.text = Some("value-123".into());
        outline(&[e])
    };
    for hidden in [
        "Password",
        "Confirm PASSWORD",
        "Contraseña",
        "Enter your PIN",
        "API token",
        "Recovery key",
        "One-time OTP",
        "CVV",
    ] {
        assert!(!mk(hidden).contains("value-123"), "{hidden}");
    }
    for shown in [
        "Spinner",
        "Option",
        "Opinion",
        "Pinterest board",
        "Name",
        "Search",
        "Tokenizer settings?",
    ] {
        let t = mk(shown);
        // "Tokenizer" contains the word token and is hidden on purpose: a false hide is the safe side.
        assert!(
            t.contains("value-123") || shown.starts_with("Token"),
            "{shown}: {t}"
        );
    }
}

#[test]
fn names_and_text_are_flattened_cut_and_cannot_break_the_outline() {
    let mut e = el("e1", "edit", "line one\nline two\t\"quoted\"\u{7}");
    e.text = Some("x".repeat(500));
    let t = outline(&[e]);
    assert_eq!(t.lines().count(), 1, "no newline from inside a name: {t}");
    assert!(t.contains("line one line two 'quoted'"), "{t}");
    assert!(t.contains('…') && t.len() < 400);
}

#[test]
fn the_outline_is_capped_in_elements_and_in_size() {
    let many: Vec<Element> = (0..1000)
        .map(|i| el(&format!("e{i}"), "button", "B"))
        .collect();
    let t = outline(&many);
    assert_eq!(
        t.lines().filter(|l| l.starts_with('e')).count(),
        MAX_ELEMENTS
    );
    assert!(t.ends_with("[outline cut]\n"));
    let long: Vec<Element> = (0..200)
        .map(|i| el(&format!("e{i}"), "button", &"n".repeat(119)))
        .collect();
    let t = outline(&long);
    assert!(t.len() <= MAX_OUTLINE + 20, "{}", t.len());
    assert!(t.contains("[outline cut]"));
    assert_eq!(outline(&[]), "(nothing readable in this window)\n");
}

#[test]
fn a_helper_that_fails_gives_a_plain_message() {
    struct Broken;
    impl Ui for Broken {
        fn windows(&self) -> Result<Vec<Window>, String> {
            Err("COM error 0x80004005 at C:\\secret\\path".into())
        }
        fn tree(&self, _: &str) -> Result<Vec<Element>, String> {
            Err("boom".into())
        }
    }
    let e = windows(&Broken, 1, &[]).unwrap_err();
    assert!(!e.contains("secret") && !e.contains("0x8000"), "{e}");
    assert!(look(&Broken, "1", 1, &[]).is_err());
}

mod wire {
    use super::*;
    use jarvis_tools::ui::{
        decode_elements, decode_request, decode_windows, encode_elements, encode_error,
        encode_request, encode_windows, Request,
    };

    #[test]
    fn requests_and_answers_round_trip() {
        for r in [Request::Windows, Request::Tree("12345".into())] {
            assert_eq!(decode_request(&encode_request(&r)).unwrap(), r);
        }
        let ws = vec![win("77", "notepad", "a\"b", 9)];
        assert_eq!(decode_windows(&encode_windows(&ws)).unwrap(), ws);
        let mut e = el("e1", "edit", "Name");
        e.text = Some("Ada".into());
        e.depth = 3;
        assert_eq!(
            decode_elements(&encode_elements(&[e.clone()])).unwrap(),
            vec![e]
        );
    }

    #[test]
    fn a_request_names_a_numeric_handle_and_nothing_else() {
        for bad in [
            "",
            "{}",
            "[1]",
            "{\"op\":\"kill\"}",
            "{\"op\":\"tree\"}",
            "{\"op\":\"tree\",\"window\":\"../x\"}",
            "{\"op\":\"tree\",\"window\":\"\"}",
            "{\"op\":\"tree\",\"window\":123}",
            "{\"op\":\"tree\",\"window\":\"123456789012345678901\"}",
        ] {
            assert!(decode_request(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_hostile_or_broken_answer_is_capped_or_refused_and_missing_flags_mean_the_safe_thing() {
        for bad in [
            "",
            "nonsense",
            "{}",
            "{\"ok\":false}",
            "{\"ok\":true}",
            "{\"ok\":true,\"windows\":3}",
            "{\"ok\":false,\"windows\":[]}",
        ] {
            assert!(decode_windows(bad).is_err(), "{bad}");
        }
        // Wrong types become empty values, never a panic; sizes are capped.
        let many = serde_json::json!({"ok": true, "elements": (0..5000).map(|i| serde_json::json!({"id": format!("e{i}")})).collect::<Vec<_>>()}).to_string();
        let es = decode_elements(&many).unwrap();
        assert_eq!(es.len(), 3000);
        // Nothing said about a password flag, off-screen or size: treated as a password, off-screen and empty.
        assert!(es[0].password && es[0].offscreen && es[0].empty && !es[0].enabled);
        assert!(outline(&es).starts_with("(nothing readable"));
        let big = serde_json::json!({"ok": true, "windows": [{"id": "1", "title": "x".repeat(100000), "program": 5, "pid": -1}]}).to_string();
        let w = decode_windows(&big).unwrap();
        assert_eq!(w[0].title.len(), 2000);
        assert_eq!((w[0].program.as_str(), w[0].pid), ("", 0));
        let deep = serde_json::json!({"ok": true, "elements": [{"id": "e1", "depth": 9999, "password": false, "empty": false, "offscreen": false}]}).to_string();
        assert_eq!(decode_elements(&deep).unwrap()[0].depth, 8);
        assert!(!encode_error("COM 0x80004005 \u{7}").contains('\u{7}'));
    }
}

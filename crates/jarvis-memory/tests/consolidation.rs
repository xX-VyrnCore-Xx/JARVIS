//! Consolidation: supersession and contradictions (REQ-MEMORY-002, TEST-MEMORY-002).

use jarvis_contracts::ErrorCode;
use jarvis_memory::{Candidate, Current, Intent, MemType, Memory, Sensitivity, State};
use jarvis_store::Store;

const T1: i64 = 1_000;
const T2: i64 = 2_000;
const T3: i64 = 3_000;

fn setup(tag: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jmc-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("jarvis.db")).unwrap()
}

fn mem(s: &Store) -> Memory<'_> {
    Memory::new(s, &["user", "conversation"])
}

fn cand(body: &str) -> Candidate {
    Candidate {
        kind: MemType::Semantic,
        scope: "owner".into(),
        actor: "owner".into(),
        body: body.into(),
        source: "user:chat-1".into(),
        confidence: 80,
        sensitivity: Sensitivity::Normal,
    }
}

fn count(s: &Store) -> i64 {
    s.read(|c| c.query_row("SELECT COUNT(*) FROM mem_items", [], |r| r.get(0)))
        .unwrap()
}

#[test]
fn test_memory_002_a_new_preference_supersedes_the_old_without_deleting_history() {
    let s = setup("supersede");
    let m = mem(&s);
    let vim = m
        .state(&cand("editor is vim"), "editor", Intent::Replace, T1)
        .unwrap();
    let emacs = m
        .state(&cand("editor is emacs"), "editor", Intent::Replace, T2)
        .unwrap();
    assert!(vim.created && emacs.created);
    let Current::One(now) = m.current("owner", "editor").unwrap() else {
        panic!("one current")
    };
    assert_eq!(now.body, "editor is emacs");
    assert_eq!(now.supersedes.as_deref(), Some(vim.id.as_str()));
    // The old one is still there, closed at the moment of the change, with its sources.
    let old = m.get(&vim.id).unwrap().unwrap();
    assert_eq!((old.state, old.valid_to), (State::Superseded, Some(T2)));
    assert_eq!(old.sources, vec!["user:chat-1".to_string()]);
    assert_eq!(count(&s), 2, "nothing was deleted");
    let h: Vec<_> = m
        .history("owner", "editor")
        .unwrap()
        .into_iter()
        .map(|i| i.body)
        .collect();
    assert_eq!(h, vec!["editor is vim", "editor is emacs"]);
    // What was true at a time.
    let at = |t| -> Vec<String> {
        m.as_of("owner", "editor", t)
            .unwrap()
            .into_iter()
            .map(|i| i.body)
            .collect()
    };
    assert_eq!(at(T1), vec!["editor is vim"]);
    assert_eq!(at(T2 - 1), vec!["editor is vim"]);
    assert_eq!(at(T2), vec!["editor is emacs"]);
    assert!(at(T1 - 1).is_empty());
}

#[test]
fn contradictory_observations_are_kept_as_alternatives() {
    let s = setup("alt");
    let m = mem(&s);
    let mut c = cand("favorite color is blue");
    c.source = "conversation:c1".into();
    m.state(&c, "color", Intent::Observe, T1).unwrap();
    let mut c = cand("favorite color is red");
    c.source = "conversation:c2".into();
    m.state(&c, "color", Intent::Observe, T2).unwrap();
    let Current::Conflict(alts) = m.current("owner", "color").unwrap() else {
        panic!("conflict")
    };
    let mut bodies: Vec<_> = alts.iter().map(|i| i.body.as_str()).collect();
    bodies.sort_unstable();
    assert_eq!(
        bodies,
        vec!["favorite color is blue", "favorite color is red"]
    );
    assert!(alts
        .iter()
        .all(|i| i.state == State::Alternative && i.valid_to.is_none()));
    assert_eq!(
        m.as_of("owner", "color", T3).unwrap().len(),
        2,
        "both are still open"
    );
    // A third observation joins them.
    let mut c = cand("favorite color is green");
    c.source = "conversation:c3".into();
    m.state(&c, "color", Intent::Observe, T3).unwrap();
    let Current::Conflict(alts) = m.current("owner", "color").unwrap() else {
        panic!()
    };
    assert_eq!(alts.len(), 3);
}

#[test]
fn only_the_owner_resolves_and_the_losers_stay_as_history() {
    let s = setup("resolve");
    let m = mem(&s);
    let blue = m
        .state(&cand("color is blue"), "color", Intent::Observe, T1)
        .unwrap();
    let red = m
        .state(&cand("color is red"), "color", Intent::Observe, T2)
        .unwrap();
    let e = m
        .resolve("owner", "color", &red.id, "agent:helper", T3)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
    assert!(matches!(
        m.current("owner", "color").unwrap(),
        Current::Conflict(_)
    ));
    let e = m
        .resolve("owner", "color", "mem-nope", "owner", T3)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    m.resolve("owner", "color", &red.id, "owner", T3).unwrap();
    let Current::One(won) = m.current("owner", "color").unwrap() else {
        panic!()
    };
    assert_eq!(
        (won.id.as_str(), won.state),
        (red.id.as_str(), State::Current)
    );
    let lost = m.get(&blue.id).unwrap().unwrap();
    assert_eq!((lost.state, lost.valid_to), (State::Superseded, Some(T3)));
    assert_eq!(count(&s), 2);
    // Resolving again, or naming something that is not an open alternative, is refused.
    assert!(m.resolve("owner", "color", &red.id, "owner", T3).is_err());
}

#[test]
fn restating_an_old_value_revives_it_but_a_mere_observation_does_not() {
    let s = setup("revive");
    let m = mem(&s);
    let vim = m
        .state(&cand("editor is vim"), "editor", Intent::Replace, T1)
        .unwrap();
    m.state(&cand("editor is emacs"), "editor", Intent::Replace, T2)
        .unwrap();
    // Seen again in passing: only a source link, history stays history.
    let mut c = cand("editor is vim");
    c.source = "conversation:c9".into();
    let o = m.state(&c, "editor", Intent::Observe, T3).unwrap();
    assert!(!o.created && o.id == vim.id);
    let Current::One(cur) = m.current("owner", "editor").unwrap() else {
        panic!()
    };
    assert_eq!(cur.body, "editor is emacs");
    assert_eq!(m.get(&vim.id).unwrap().unwrap().sources.len(), 2);
    // Stated again by the owner: it is current again, and emacs is closed.
    m.state(&cand("editor is vim"), "editor", Intent::Replace, T3 + 1)
        .unwrap();
    let Current::One(cur) = m.current("owner", "editor").unwrap() else {
        panic!()
    };
    assert_eq!((cur.body.as_str(), cur.valid_to), ("editor is vim", None));
    assert_ne!(
        cur.id, vim.id,
        "a restatement is a new version, the old interval stays"
    );
    assert_eq!(count(&s), 3);
    assert_eq!(m.as_of("owner", "editor", T1).unwrap()[0].id, vim.id);
    let emacs = m
        .history("owner", "editor")
        .unwrap()
        .into_iter()
        .find(|i| i.body.contains("emacs"))
        .unwrap();
    assert_eq!(
        (emacs.state, emacs.valid_to),
        (State::Superseded, Some(T3 + 1))
    );
}

#[test]
fn a_replace_closes_every_open_alternative() {
    let s = setup("replace-conflict");
    let m = mem(&s);
    m.state(&cand("color is blue"), "color", Intent::Observe, T1)
        .unwrap();
    m.state(&cand("color is red"), "color", Intent::Observe, T2)
        .unwrap();
    m.state(&cand("color is green"), "color", Intent::Replace, T3)
        .unwrap();
    let Current::One(cur) = m.current("owner", "color").unwrap() else {
        panic!()
    };
    assert_eq!(cur.body, "color is green");
    let open = m
        .history("owner", "color")
        .unwrap()
        .into_iter()
        .filter(|i| i.valid_to.is_none())
        .count();
    assert_eq!(open, 1);
    assert_eq!(count(&s), 3);
}

#[test]
fn the_same_statement_twice_and_other_keys_or_scopes_are_independent() {
    let s = setup("indep");
    let m = mem(&s);
    m.state(&cand("editor is vim"), "editor", Intent::Replace, T1)
        .unwrap();
    let again = m
        .state(&cand("editor is vim"), "editor", Intent::Replace, T2)
        .unwrap();
    assert!(!again.created);
    let Current::One(c) = m.current("owner", "editor").unwrap() else {
        panic!()
    };
    assert_eq!(
        (c.valid_to, c.valid_from),
        (None, T1),
        "a repeat does not restart the clock"
    );
    // Another key and another scope do not touch it.
    m.state(&cand("shell is zsh"), "shell", Intent::Replace, T2)
        .unwrap();
    let mut o = cand("editor is nano");
    o.scope = "shared:team".into();
    m.state(&o, "editor", Intent::Replace, T2).unwrap();
    let Current::One(c) = m.current("owner", "editor").unwrap() else {
        panic!()
    };
    assert_eq!(c.body, "editor is vim");
    assert!(matches!(
        m.current("owner", "missing").unwrap(),
        Current::None
    ));
    assert_eq!(count(&s), 3);
}

#[test]
fn a_refused_replacement_changes_nothing() {
    let s = setup("refused");
    let m = mem(&s);
    m.state(&cand("editor is vim"), "editor", Intent::Replace, T1)
        .unwrap();
    let key = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
    assert!(m
        .state(
            &cand(&format!("editor is {key}")),
            "editor",
            Intent::Replace,
            T2
        )
        .is_err());
    let mut agent = cand("editor is ed");
    agent.actor = "agent:helper".into();
    assert_eq!(
        m.state(&agent, "editor", Intent::Replace, T2)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    for bad in ["", "a\nb", &"k".repeat(201)] {
        assert_eq!(
            m.state(&cand("x"), bad, Intent::Replace, T2)
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );
    }
    let Current::One(c) = m.current("owner", "editor").unwrap() else {
        panic!()
    };
    assert_eq!((c.body.as_str(), c.valid_to), ("editor is vim", None));
    assert_eq!(count(&s), 1);
}

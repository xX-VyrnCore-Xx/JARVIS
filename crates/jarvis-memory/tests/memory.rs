//! Memory model and store (REQ-MEMORY-001, part of REQ-MEMORY-002; TEST-MEMORY-001).

use jarvis_contracts::ErrorCode;
use jarvis_memory::{Candidate, MemType, Memory, Sensitivity};
use jarvis_store::Store;
use std::path::PathBuf;

const NOW: i64 = 1_000_000;

fn setup(tag: &str) -> (Store, PathBuf) {
    let d = std::env::temp_dir().join(format!("jmem-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    (Store::open(&d.join("jarvis.db")).unwrap(), d)
}

fn mem(s: &Store) -> Memory<'_> {
    Memory::new(s, &["user", "conversation", "tool"])
}

fn cand(kind: MemType, body: &str) -> Candidate {
    Candidate {
        kind,
        scope: "owner".into(),
        actor: "owner".into(),
        body: body.into(),
        source: "user:chat-1".into(),
        confidence: 80,
        sensitivity: Sensitivity::Normal,
    }
}

type Edit = Box<dyn Fn(&mut Candidate)>;

fn rows(s: &Store, table: &str) -> i64 {
    s.read(|c| c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)))
        .unwrap()
}

#[test]
fn test_memory_001_all_nine_types_have_schema_access_and_retention() {
    assert_eq!(MemType::ALL.len(), 9);
    let names: std::collections::BTreeSet<_> = MemType::ALL.iter().map(|t| t.name()).collect();
    assert_eq!(names.len(), 9, "names are distinct");
    let (s, _) = setup("types");
    let m = mem(&s);
    for t in MemType::ALL {
        let meta = t.meta();
        assert!(!meta.schema.is_empty(), "{} has a schema", t.name());
        let out = m
            .propose(&cand(t, &format!("a {} entry", t.name())), NOW)
            .unwrap();
        let item = m.get(&out.id).unwrap().unwrap();
        assert_eq!(item.kind, t);
        assert_eq!(item.retain_until, meta.retention_ms.map(|r| NOW + r));
        assert!(item.sensitivity >= meta.min_sensitivity);
    }
    assert_eq!(rows(&s, "mem_items"), 9);
    // Working and short-term context expire; identity and personal never do on their own.
    assert!(MemType::Working.meta().retention_ms.is_some());
    assert!(MemType::ShortTerm.meta().retention_ms.is_some());
    assert!(MemType::Identity.meta().retention_ms.is_none());
    assert!(MemType::Personal.meta().retention_ms.is_none());
}

#[test]
fn personal_and_identity_are_owner_written_and_at_least_sensitive() {
    let (s, _) = setup("access");
    let m = mem(&s);
    for t in [MemType::Personal, MemType::Identity] {
        let mut c = cand(t, "likes tea");
        c.actor = "agent:researcher".into();
        c.scope = "agent:researcher".into();
        assert_eq!(
            m.propose(&c, NOW).unwrap_err().code,
            ErrorCode::PermissionDenied
        );
        let out = m.propose(&cand(t, "likes tea"), NOW).unwrap();
        assert_eq!(
            m.get(&out.id).unwrap().unwrap().sensitivity,
            Sensitivity::Sensitive
        );
    }
    // An agent may write an episodic memory in its own scope but not in the owner's.
    let mut c = cand(MemType::Episodic, "ran a search");
    c.actor = "agent:researcher".into();
    assert_eq!(
        m.propose(&c, NOW).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    c.scope = "agent:researcher".into();
    assert!(m.propose(&c, NOW).is_ok());
}

#[test]
fn a_secret_is_refused_without_echo_and_leaves_nothing() {
    let (s, _) = setup("secret");
    let m = mem(&s);
    let key = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
    let e = m
        .propose(&cand(MemType::Semantic, &format!("my key is {key}")), NOW)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(!format!("{e:?}").contains(&key));
    assert_eq!(rows(&s, "mem_items"), 0);
    assert_eq!(rows(&s, "mem_sources"), 0);
}

#[test]
fn an_unauthorized_source_is_refused() {
    let (s, _) = setup("source");
    let m = mem(&s);
    for src in [
        "web:evil.example",
        "file:/etc/passwd",
        "user",
        ":x",
        "user:",
        "user:a\nb",
    ] {
        let mut c = cand(MemType::Semantic, "fact");
        c.source = src.into();
        assert!(m.propose(&c, NOW).is_err(), "{src}");
    }
    assert_eq!(rows(&s, "mem_items"), 0);
    let mut c = cand(MemType::Semantic, "fact");
    c.source = "tool:calendar".into();
    assert!(m.propose(&c, NOW).is_ok());
}

#[test]
fn a_duplicate_adds_a_source_link_not_a_second_item() {
    let (s, _) = setup("dedup");
    let m = mem(&s);
    let a = m
        .propose(&cand(MemType::Semantic, "the sky is blue"), NOW)
        .unwrap();
    assert!(a.created);
    let mut c = cand(MemType::Semantic, "the sky is blue");
    c.source = "conversation:c2".into();
    c.confidence = 95;
    let b = m.propose(&c, NOW + 5).unwrap();
    assert!(!b.created);
    assert_eq!(a.id, b.id);
    assert_eq!(rows(&s, "mem_items"), 1);
    let item = m.get(&a.id).unwrap().unwrap();
    assert_eq!(
        item.sources,
        vec!["conversation:c2".to_string(), "user:chat-1".to_string()]
    );
    assert_eq!(item.confidence, 95, "the higher confidence is kept");
    let mut low = cand(MemType::Semantic, "the sky is blue");
    low.source = "tool:atlas".into();
    low.confidence = 10;
    m.propose(&low, NOW + 6).unwrap();
    assert_eq!(
        m.get(&a.id).unwrap().unwrap().confidence,
        95,
        "a weaker repeat never lowers it"
    );
    // Same text under another type or scope is a different memory.
    assert!(
        m.propose(&cand(MemType::Episodic, "the sky is blue"), NOW)
            .unwrap()
            .created
    );
    let mut o = cand(MemType::Semantic, "the sky is blue");
    o.scope = "shared:team".into();
    assert!(m.propose(&o, NOW).unwrap().created);
    assert_eq!(rows(&s, "mem_items"), 3);
}

#[test]
fn malformed_candidates_are_rejected_before_any_write() {
    let (s, _) = setup("invalid");
    let m = mem(&s);
    let big = "x".repeat(8 * 1024 + 1);
    let cases: Vec<(&str, Edit)> = vec![
        ("empty body", Box::new(|c| c.body.clear())),
        ("control char", Box::new(|c| c.body = "a\u{0}b".into())),
        ("too long", Box::new(move |c| c.body = big.clone())),
        ("bad scope", Box::new(|c| c.scope = "everyone".into())),
        ("empty scope id", Box::new(|c| c.scope = "agent:".into())),
        ("confidence", Box::new(|c| c.confidence = 101)),
        ("empty actor", Box::new(|c| c.actor.clear())),
    ];
    for (name, f) in cases {
        let mut c = cand(MemType::Semantic, "fact");
        f(&mut c);
        assert_eq!(
            m.propose(&c, NOW).unwrap_err().code,
            ErrorCode::InvalidArgument,
            "{name}"
        );
    }
    assert_eq!(rows(&s, "mem_items"), 0);
}

#[test]
fn memory_survives_a_restart() {
    let (s, d) = setup("restart");
    let m = Memory::new(&s, &["user"]);
    let id = m
        .propose(&cand(MemType::Procedural, "run tests before pushing"), NOW)
        .unwrap()
        .id;
    drop(m);
    drop(s);
    let s = Store::open(&d.join("jarvis.db")).unwrap();
    let m = Memory::new(&s, &["user"]);
    assert_eq!(
        m.get(&id).unwrap().unwrap().body,
        "run tests before pushing"
    );
}

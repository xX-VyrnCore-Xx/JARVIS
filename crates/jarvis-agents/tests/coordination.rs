//! Coordination (REQ-AGENTS-003, TEST-AGENTS-003): evidence by reference, isolated private
//! context, revisioned writes serialized or rejected by the core, limits, outcomes.

use jarvis_agents::{Agents, Coordinator, Kind, Limits, Manifest, Policy};
use jarvis_contracts::ErrorCode;
use jarvis_security::policy::Risk;
use jarvis_store::Store;

const NOW: i64 = 1_000;
const H64: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn store(tag: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jco-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("jarvis.db")).unwrap()
}

fn agent(id: &str, scopes: &[&str]) -> Manifest {
    Manifest {
        id: id.into(),
        version: "1.0.0".into(),
        kind: Kind::Permanent,
        profile: "coding".into(),
        objective: "work".into(),
        tools: vec!["fs.list".into()],
        context_scope: scopes.iter().map(|s| (*s).into()).collect(),
        budget_calls: 10,
        expires_at_ms: None,
        parent: None,
    }
}

fn setup(s: &Store) -> Agents<'_> {
    let a = Agents::new(s, Policy::up_to(Risk::R2));
    a.create(&agent("alice", &["project:a"]), NOW).unwrap();
    a.create(&agent("bob", &["project:a", "project:b"]), NOW)
        .unwrap();
    a.create(&agent("carol", &["project:b"]), NOW).unwrap();
    a
}

#[test]
fn evidence_is_shared_by_reference_and_only_inside_a_scope_both_agents_hold() {
    let s = store("evidence");
    let a = setup(&s);
    let c = Coordinator::new(&a, Limits::default());
    let id = c
        .share_evidence("alice", "project:a", "obj:report-1", H64, NOW)
        .unwrap();
    assert!(!id.is_empty());
    let seen = c.evidence_for("bob", NOW).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        (
            seen[0].reference.as_str(),
            seen[0].sha256.as_str(),
            seen[0].from.as_str()
        ),
        ("obj:report-1", H64, "alice")
    );
    assert!(
        c.evidence_for("carol", NOW).unwrap().is_empty(),
        "carol has no access to project:a"
    );
    // Sharing into a scope the sharer does not hold is refused; so are malformed references.
    assert_eq!(
        c.share_evidence("alice", "project:b", "obj:x", H64, NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    for (r, h) in [
        ("", H64),
        ("obj:x", "nothex"),
        ("obj:\n", H64),
        (&"x".repeat(300), H64),
    ] {
        assert_eq!(
            c.share_evidence("alice", "project:a", r, h, NOW)
                .unwrap_err()
                .code,
            ErrorCode::InvalidArgument
        );
    }
    // The table holds a reference and a hash, never content.
    let cols: Vec<String> = s
        .read(|c| {
            let mut q = c.prepare("SELECT name FROM pragma_table_info('agent_evidence')")?;
            let v = q.query_map([], |r| r.get(0))?.collect();
            v
        })
        .unwrap();
    assert!(
        !cols
            .iter()
            .any(|c| c == "content" || c == "value" || c == "body"),
        "{cols:?}"
    );
    // A retired agent shares and reads nothing, and its earlier evidence is no longer offered.
    a.retire("alice").unwrap();
    assert_eq!(
        c.share_evidence("alice", "project:a", "obj:y", H64, NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        c.evidence_for("alice", NOW).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert!(c.evidence_for("bob", NOW).unwrap().is_empty());
}

#[test]
fn private_context_belongs_to_one_agent_not_even_its_parent_or_the_core_caller() {
    let s = store("private");
    let a = setup(&s);
    let c = Coordinator::new(&a, Limits::default());
    c.put_private("alice", "notes", "my plan", NOW).unwrap();
    assert_eq!(
        c.get_private("alice", "alice", "notes", NOW).unwrap(),
        "my plan"
    );
    for who in ["bob", "carol"] {
        assert_eq!(
            c.get_private(who, "alice", "notes", NOW).unwrap_err().code,
            ErrorCode::PermissionDenied,
            "{who}"
        );
    }
    assert_eq!(
        c.get_private("alice", "alice", "missing", NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    // A parent cannot read a child's private context either.
    let mut kid = agent("kid", &["project:a"]);
    kid.parent = Some("alice".into());
    kid.kind = Kind::Temporary;
    kid.expires_at_ms = Some(NOW + 1000);
    kid.budget_calls = 2;
    a.create(&kid, NOW).unwrap();
    c.put_private("kid", "scratch", "child secret", NOW)
        .unwrap();
    assert_eq!(
        c.get_private("alice", "kid", "scratch", NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    // Limits on size and count.
    assert_eq!(
        c.put_private("alice", "big", &"x".repeat(70_000), NOW)
            .unwrap_err()
            .code,
        ErrorCode::ResourceExhausted
    );
    let small = Limits {
        max_private_keys: 2,
        ..Limits::default()
    };
    let c2 = Coordinator::new(&a, small);
    c2.put_private("bob", "k1", "v", NOW).unwrap();
    c2.put_private("bob", "k2", "v", NOW).unwrap();
    c2.put_private("bob", "k2", "v2", NOW).unwrap(); // overwriting is not a new key
    assert_eq!(
        c2.put_private("bob", "k3", "v", NOW).unwrap_err().code,
        ErrorCode::ResourceExhausted
    );
    // Retiring an agent wipes its private context (and its descendants').
    c.retire("alice").unwrap();
    let left: i64 = s
        .read(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM agent_private WHERE agent_id IN ('alice','kid')",
                [],
                |r| r.get(0),
            )
        })
        .unwrap();
    assert_eq!(left, 0);
    assert_eq!(
        c.get_private("alice", "alice", "notes", NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
}

#[test]
fn test_agents_003_conflicting_writes_are_rejected_by_revision() {
    let s = store("conflict");
    let a = setup(&s);
    let c = Coordinator::new(&a, Limits::default());
    assert_eq!(c.read_shared("project:a/plan").unwrap(), None);
    // Creating needs revision 0; the first writer wins and both agents saw the same revision.
    assert_eq!(
        c.propose("alice", "project:a/plan", 0, "alice's plan", NOW)
            .unwrap(),
        1
    );
    let err = c
        .propose("bob", "project:a/plan", 0, "bob's plan", NOW)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert!(err.message.contains("revision"), "{}", err.message);
    assert_eq!(
        c.read_shared("project:a/plan").unwrap(),
        Some(("alice's plan".into(), 1)),
        "the loser changed nothing"
    );
    // Bob reads again and writes from the current revision.
    assert_eq!(
        c.propose("bob", "project:a/plan", 1, "merged plan", NOW)
            .unwrap(),
        2
    );
    assert!(c
        .propose("alice", "project:a/plan", 1, "stale again", NOW)
        .is_err());
    assert!(c
        .propose("alice", "project:a/plan", 3, "from the future", NOW)
        .is_err());
    // Both outcomes are logged.
    let (applied, rejected): (i64, i64) = s
        .read(|c| {
            Ok((
                c.query_row(
                    "SELECT COUNT(*) FROM agent_proposals WHERE state='APPLIED'",
                    [],
                    |r| r.get(0),
                )?,
                c.query_row(
                    "SELECT COUNT(*) FROM agent_proposals WHERE state='REJECTED'",
                    [],
                    |r| r.get(0),
                )?,
            ))
        })
        .unwrap();
    assert_eq!((applied, rejected), (2, 3));
}

#[test]
fn many_agents_racing_on_one_revision_produce_exactly_one_winner() {
    let s = store("race");
    let a = setup(&s);
    let c = Coordinator::new(&a, Limits::default());
    let wins = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for who in ["alice", "bob"] {
            for i in 0..4 {
                let (c, wins) = (&c, &wins);
                sc.spawn(move || {
                    if c.propose(who, "project:a/slot", 0, &format!("{who}-{i}"), NOW)
                        .is_ok()
                    {
                        wins.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                });
            }
        }
    });
    assert_eq!(wins.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(c.read_shared("project:a/slot").unwrap().unwrap().1, 1);
}

#[test]
fn test_agents_003_writes_can_be_serialized_by_the_core_so_none_is_lost() {
    let s = store("serial");
    let a = setup(&s);
    let c = Coordinator::new(&a, Limits::default());
    std::thread::scope(|sc| {
        for who in ["alice", "bob"] {
            for i in 0..4 {
                let c = &c;
                sc.spawn(move || {
                    c.propose_serialized(
                        who,
                        "project:a/log",
                        &format!("{who}{i}"),
                        NOW,
                        |cur, mine| {
                            Some(if cur.is_empty() {
                                mine.to_string()
                            } else {
                                format!("{cur},{mine}")
                            })
                        },
                    )
                    .unwrap();
                });
            }
        }
    });
    let (v, rev) = c.read_shared("project:a/log").unwrap().unwrap();
    assert_eq!(v.split(',').count(), 8, "{v}");
    assert_eq!(rev, 8);
    let mut parts: Vec<&str> = v.split(',').collect();
    parts.sort_unstable();
    parts.dedup();
    assert_eq!(parts.len(), 8, "no write twice, none lost");
    // A merge that cannot reconcile rejects the proposal and changes nothing.
    let err = c
        .propose_serialized("alice", "project:a/log", "x", NOW, |_, _| None)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert_eq!(c.read_shared("project:a/log").unwrap().unwrap().1, 8);
}

#[test]
fn shared_keys_are_scoped_validated_and_rate_limited() {
    let s = store("keys");
    let a = setup(&s);
    let c = Coordinator::new(
        &a,
        Limits {
            max_writes: 3,
            ..Limits::default()
        },
    );
    // carol holds only project:b.
    assert_eq!(
        c.propose("carol", "project:a/x", 0, "v", NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    for bad in [
        "noslash",
        "/x",
        "project:a/",
        "project:a/../b",
        "project:a/x/y",
        "project:a/UP",
        "project:a/a\nb",
    ] {
        assert_eq!(
            c.propose("alice", bad, 0, "v", NOW).unwrap_err().code,
            ErrorCode::InvalidArgument,
            "{bad:?}"
        );
    }
    assert_eq!(
        c.propose("alice", "project:a/v", 0, &"x".repeat(70_000), NOW)
            .unwrap_err()
            .code,
        ErrorCode::ResourceExhausted
    );
    for i in 0..3 {
        c.propose("alice", &format!("project:a/k{i}"), 0, "v", NOW)
            .unwrap();
    }
    assert_eq!(
        c.propose("alice", "project:a/k9", 0, "v", NOW)
            .unwrap_err()
            .code,
        ErrorCode::ResourceExhausted,
        "the write quota is spent"
    );
    assert_eq!(
        c.propose("bob", "project:a/k9", 0, "v", NOW).unwrap(),
        1,
        "the quota is per agent"
    );
}

#[test]
fn outcomes_are_recorded_by_the_core_once_and_summed_deterministically() {
    let s = store("outcomes");
    let a = setup(&s);
    let c = Coordinator::new(&a, Limits::default());
    assert_eq!(c.performance("alice").unwrap().runs, 0);
    c.record_outcome("t1", "alice", true, 90, NOW).unwrap();
    c.record_outcome("t2", "alice", false, 20, NOW).unwrap();
    c.record_outcome("t3", "alice", true, 70, NOW).unwrap();
    let p = c.performance("alice").unwrap();
    assert_eq!((p.runs, p.passes, p.mean_score), (3, 2, 60));
    // The same task cannot be re-scored (no rewriting history), scores are bounded, agents must exist.
    assert!(c.record_outcome("t1", "alice", true, 100, NOW).is_err());
    assert_eq!(c.performance("alice").unwrap().mean_score, 60);
    assert_eq!(
        c.record_outcome("t9", "alice", true, 101, NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        c.record_outcome("t9", "ghost", true, 50, NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        c.record_outcome("", "alice", true, 50, NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        c.performance("bob").unwrap().runs,
        0,
        "outcomes belong to one agent"
    );
}

#[test]
fn the_remaining_limits_and_key_rules_hold_on_their_own() {
    let s = store("rest");
    let a = setup(&s);
    let c = Coordinator::new(
        &a,
        Limits {
            max_evidence: 2,
            ..Limits::default()
        },
    );
    for bad in ["project:a/..", "project:a/a..b", "project:a/.."] {
        assert_eq!(
            c.propose("alice", bad, 0, "v", NOW).unwrap_err().code,
            ErrorCode::InvalidArgument,
            "{bad}"
        );
    }
    c.propose("alice", "project:a/ok.v1_x-y", 0, "v", NOW)
        .unwrap();
    for i in 0..2 {
        c.share_evidence("alice", "project:a", &format!("obj:{i}"), H64, NOW)
            .unwrap();
    }
    assert_eq!(
        c.share_evidence("alice", "project:a", "obj:9", H64, NOW)
            .unwrap_err()
            .code,
        ErrorCode::ResourceExhausted
    );
    c.share_evidence("bob", "project:a", "obj:b", H64, NOW)
        .unwrap(); // per agent
                   // A merge that grows the value past the limit is refused and nothing is written.
    c.propose("alice", "project:a/grow", 0, "small", NOW)
        .unwrap();
    let err = c
        .propose_serialized("alice", "project:a/grow", "x", NOW, |_, _| {
            Some("y".repeat(70_000))
        })
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::ResourceExhausted);
    assert_eq!(
        c.read_shared("project:a/grow").unwrap(),
        Some(("small".into(), 1))
    );
}

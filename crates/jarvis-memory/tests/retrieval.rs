//! Retrieval: hybrid search, graph, time, budget, isolation (REQ-MEMORY-003, TEST-MEMORY-003).

use jarvis_contracts::ErrorCode;
use jarvis_memory::{Candidate, Intent, MemType, Memory, Query, Sensitivity, Via};
use jarvis_store::Store;

const DAY: i64 = 86_400_000;
const T0: i64 = 1_000 * DAY;

fn setup(tag: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jmr-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("jarvis.db")).unwrap()
}

fn mem(s: &Store) -> Memory<'_> {
    Memory::new(s, &["user", "conversation"])
}

fn put(m: &Memory, scope: &str, kind: MemType, body: &str, at: i64) -> String {
    let actor = if scope.starts_with("agent:") {
        scope
    } else {
        "owner"
    };
    m.propose(
        &Candidate {
            kind,
            scope: scope.into(),
            actor: actor.into(),
            body: body.into(),
            source: "user:chat".into(),
            confidence: 80,
            sensitivity: Sensitivity::Normal,
        },
        at,
    )
    .unwrap()
    .id
}

fn q(requester: &str, text: &str, now: i64) -> Query {
    Query {
        requester: requester.into(),
        scope: None,
        text: text.into(),
        limit: 10,
        budget: 10_000,
        now,
    }
}

fn bodies(h: &[jarvis_memory::Hit]) -> Vec<&str> {
    h.iter().map(|h| h.item.body.as_str()).collect()
}

fn count(s: &Store, table: &str) -> i64 {
    s.read(|c| c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)))
        .unwrap()
}

#[test]
fn test_memory_003_cross_scope_retrieval_fails() {
    let s = setup("scope");
    let m = mem(&s);
    put(
        &m,
        "owner",
        MemType::Semantic,
        "owner secret plan alpha",
        T0,
    );
    put(&m, "agent:a", MemType::Semantic, "agent a note alpha", T0);
    put(&m, "agent:b", MemType::Semantic, "agent b note alpha", T0);
    put(&m, "shared:team", MemType::Semantic, "team note alpha", T0);
    // An agent asking for another scope is refused, not given an empty answer.
    let mut bad = q("agent:a", "alpha", T0);
    bad.scope = Some("owner".into());
    assert_eq!(
        m.search(&bad).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    bad.scope = Some("agent:b".into());
    assert_eq!(
        m.search(&bad).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Without a scope it sees only what is its own.
    assert_eq!(
        bodies(&m.search(&q("agent:a", "alpha", T0)).unwrap()),
        vec!["agent a note alpha"]
    );
    // The owner sees the owner's scope and the shared ones, never an agent's private notes.
    let mut o = bodies(&m.search(&q("owner", "alpha", T0)).unwrap())
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
    o.sort();
    assert_eq!(o, vec!["owner secret plan alpha", "team note alpha"]);
    // Sharing is the owner's policy and can be withdrawn.
    assert_eq!(
        m.share("team", "agent:a", "agent:a").unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    m.share("team", "agent:a", "owner").unwrap();
    let mut a: Vec<_> = bodies(&m.search(&q("agent:a", "alpha", T0)).unwrap())
        .into_iter()
        .map(String::from)
        .collect();
    a.sort();
    assert_eq!(a, vec!["agent a note alpha", "team note alpha"]);
    assert_eq!(
        bodies(&m.search(&q("agent:b", "alpha", T0)).unwrap()),
        vec!["agent b note alpha"]
    );
    m.unshare("team", "agent:a", "owner").unwrap();
    assert_eq!(
        bodies(&m.search(&q("agent:a", "alpha", T0)).unwrap()),
        vec!["agent a note alpha"]
    );
}

#[test]
fn test_memory_003_a_deleted_item_cannot_appear_in_results() {
    let s = setup("deleted");
    let m = mem(&s);
    let keep = put(&m, "owner", MemType::Semantic, "tea is good", T0);
    let gone = put(&m, "owner", MemType::Semantic, "tea with milk is bad", T0);
    m.link(&keep, &gone, "related", "owner", T0).unwrap();
    assert_eq!(m.search(&q("owner", "tea milk", T0)).unwrap().len(), 2);
    // Another actor's scope cannot be deleted from.
    let other = put(&m, "agent:a", MemType::Semantic, "agent tea", T0);
    assert_eq!(
        m.forget(&other, "agent:b").unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    m.forget(&gone, "owner").unwrap();
    assert_eq!(
        bodies(&m.search(&q("owner", "tea milk", T0)).unwrap()),
        vec!["tea is good"]
    );
    assert!(m.get(&gone).unwrap().is_none());
    for t in [
        "mem_items",
        "mem_sources",
        "mem_terms",
        "mem_vec",
        "mem_links",
    ] {
        let n: i64 = s
            .read(|c| {
                c.query_row(
                    &format!(
                        "SELECT COUNT(*) FROM {t} WHERE {}",
                        if t == "mem_items" {
                            "id = ?1"
                        } else if t == "mem_links" {
                            "src = ?1 OR dst = ?1"
                        } else {
                            "item_id = ?1"
                        }
                    ),
                    [&gone],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(n, 0, "{t} still mentions the deleted item");
    }
    assert_eq!(
        m.forget(&gone, "owner").unwrap_err().code,
        ErrorCode::InvalidArgument,
        "already gone"
    );
}

#[test]
fn text_and_vector_search_work_together_and_unrelated_text_finds_nothing() {
    let s = setup("hybrid");
    let m = mem(&s);
    put(&m, "owner", MemType::Semantic, "favourite colour", T0);
    put(
        &m,
        "owner",
        MemType::Semantic,
        "the printer is on the second floor",
        T0,
    );
    // Exact words.
    let h = m.search(&q("owner", "printer floor", T0)).unwrap();
    assert_eq!(bodies(&h), vec!["the printer is on the second floor"]);
    assert_eq!(h[0].via, Via::Text);
    // Different spelling: no word in common, found by the vector part.
    let h = m.search(&q("owner", "favorite color", T0)).unwrap();
    assert_eq!(bodies(&h), vec!["favourite colour"]);
    assert_eq!(h[0].via, Via::Vector);
    assert!(m
        .search(&q("owner", "quantum chromodynamics", T0))
        .unwrap()
        .is_empty());
}

#[test]
fn a_linked_item_comes_along_below_the_one_that_matched() {
    let s = setup("graph");
    let m = mem(&s);
    let a = put(
        &m,
        "owner",
        MemType::Semantic,
        "project falcon deadline is friday",
        T0,
    );
    let b = put(&m, "owner", MemType::Semantic, "maria leads the team", T0);
    let c = put(
        &m,
        "owner",
        MemType::Semantic,
        "unrelated gardening note",
        T0,
    );
    assert_eq!(
        bodies(&m.search(&q("owner", "falcon deadline", T0)).unwrap()),
        vec!["project falcon deadline is friday"]
    );
    m.link(&a, &b, "owner_of", "owner", T0).unwrap();
    let h = m.search(&q("owner", "falcon deadline", T0)).unwrap();
    assert_eq!(
        bodies(&h),
        vec!["project falcon deadline is friday", "maria leads the team"]
    );
    assert_eq!((h[0].via, h[1].via), (Via::Text, Via::Graph));
    assert!(h[0].score > h[1].score);
    // The link works from either end, and an unlinked item stays out.
    let h = m.search(&q("owner", "maria", T0)).unwrap();
    assert!(bodies(&h).contains(&"project falcon deadline is friday"));
    assert!(!bodies(&h).contains(&"unrelated gardening note"));
    // Links need two real items the actor can see; an agent cannot link into the owner's scope.
    assert_eq!(
        m.link(&a, "mem-nope", "x", "owner", T0).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    let own = put(&m, "agent:a", MemType::Semantic, "agent note", T0);
    assert_eq!(
        m.link(&own, &c, "x", "agent:a", T0).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        m.link(&a, &b, "bad relation!", "owner", T0)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
}

#[test]
fn newer_ranks_first_and_closed_or_expired_items_are_left_out() {
    let s = setup("time");
    let m = mem(&s);
    put(
        &m,
        "owner",
        MemType::Episodic,
        "met the supplier about pricing",
        T0,
    );
    put(
        &m,
        "owner",
        MemType::Episodic,
        "met the supplier about delivery",
        T0 + 60 * DAY,
    );
    let h = m
        .search(&q("owner", "met the supplier", T0 + 61 * DAY))
        .unwrap();
    assert_eq!(
        bodies(&h),
        vec![
            "met the supplier about delivery",
            "met the supplier about pricing"
        ]
    );
    // A superseded statement is history, not an answer.
    let key = |t, body: &str, intent| {
        m.state(
            &Candidate {
                kind: MemType::Semantic,
                scope: "owner".into(),
                actor: "owner".into(),
                body: body.into(),
                source: "user:chat".into(),
                confidence: 80,
                sensitivity: Sensitivity::Normal,
            },
            "editor",
            intent,
            t,
        )
        .unwrap()
    };
    key(T0, "editor is vim", Intent::Replace);
    key(T0 + DAY, "editor is emacs", Intent::Replace);
    assert_eq!(
        bodies(&m.search(&q("owner", "editor", T0 + 2 * DAY)).unwrap()),
        vec!["editor is emacs"]
    );
    // Working memory is kept one day; after that it does not come back even though it is stored.
    put(&m, "owner", MemType::Working, "draft email to bob", T0);
    assert_eq!(
        m.search(&q("owner", "draft email", T0 + DAY / 2))
            .unwrap()
            .len(),
        1
    );
    assert!(m
        .search(&q("owner", "draft email", T0 + 2 * DAY))
        .unwrap()
        .is_empty());
}

#[test]
fn a_contested_subject_is_returned_with_its_alternatives_marked() {
    let s = setup("alt");
    let m = mem(&s);
    for (t, b) in [(T0, "color is blue"), (T0 + 1, "color is red")] {
        m.state(
            &Candidate {
                kind: MemType::Semantic,
                scope: "owner".into(),
                actor: "owner".into(),
                body: b.into(),
                source: "conversation:c".into(),
                confidence: 70,
                sensitivity: Sensitivity::Normal,
            },
            "color",
            Intent::Observe,
            t,
        )
        .unwrap();
    }
    let h = m.search(&q("owner", "color", T0 + 2)).unwrap();
    assert_eq!(h.len(), 2);
    assert!(h
        .iter()
        .all(|h| h.item.state == jarvis_memory::State::Alternative));
}

#[test]
fn the_budget_and_the_limit_bound_the_answer_and_the_order_is_stable() {
    let s = setup("budget");
    let m = mem(&s);
    for i in 0..6 {
        put(
            &m,
            "owner",
            MemType::Semantic,
            &format!("note {i} about apples {}", "x".repeat(20)),
            T0,
        );
    }
    let all = m.search(&q("owner", "apples", T0)).unwrap();
    assert_eq!(all.len(), 6);
    let one = all[0].item.body.len();
    let mut b = q("owner", "apples", T0);
    b.budget = one * 3 + 1;
    let h = m.search(&b).unwrap();
    assert_eq!(h.len(), 3);
    assert!(h.iter().map(|h| h.item.body.len()).sum::<usize>() <= b.budget);
    b.budget = one - 1;
    assert!(m.search(&b).unwrap().is_empty());
    let mut l = q("owner", "apples", T0);
    l.limit = 2;
    assert_eq!(m.search(&l).unwrap().len(), 2);
    // Equal scores come back in the same order every time.
    let ids = |h: &[jarvis_memory::Hit]| h.iter().map(|h| h.item.id.clone()).collect::<Vec<_>>();
    assert_eq!(
        ids(&all),
        ids(&m.search(&q("owner", "apples", T0)).unwrap())
    );
    // A long item that does not fit is skipped, not allowed to block shorter ones behind it.
    put(
        &m,
        "owner",
        MemType::Semantic,
        &format!("apples {}", "y ".repeat(300)),
        T0 + 1,
    );
    let mut small = q("owner", "apples", T0 + 1);
    small.budget = one * 2;
    let h = m.search(&small).unwrap();
    assert_eq!(h.len(), 2);
    assert!(h.iter().all(|h| h.item.body.len() <= one));
}

#[test]
fn bad_queries_are_rejected() {
    let s = setup("bad");
    let m = mem(&s);
    put(&m, "owner", MemType::Semantic, "something", T0);
    let cases: Vec<(&str, Query)> = vec![
        ("empty text", q("owner", "   ", T0)),
        ("control", q("owner", "a\u{0}b", T0)),
        ("long", q("owner", &"w ".repeat(2000), T0)),
        ("requester", q("everyone", "something", T0)),
        (
            "limit 0",
            Query {
                limit: 0,
                ..q("owner", "something", T0)
            },
        ),
        (
            "limit big",
            Query {
                limit: 1000,
                ..q("owner", "something", T0)
            },
        ),
        (
            "scope",
            Query {
                scope: Some("nowhere".into()),
                ..q("owner", "something", T0)
            },
        ),
    ];
    for (n, c) in cases {
        assert_eq!(
            m.search(&c).unwrap_err().code,
            ErrorCode::InvalidArgument,
            "{n}"
        );
    }
    assert_eq!(count(&s, "mem_items"), 1);
}

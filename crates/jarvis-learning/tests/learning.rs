//! Learning: feedback, versioned pipeline, governance (REQ-LEARNING-001/002/003).

use jarvis_contracts::ErrorCode;
use jarvis_learning::{Case, Kind, Learning, Registry, Split};
use jarvis_store::Store;

const T: i64 = 1_000;

fn setup(tag: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jln-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("jarvis.db")).unwrap()
}

fn cases(n: usize) -> Vec<Case> {
    (0..n)
        .map(|i| Case {
            input: format!("q{i}"),
            expected: format!("a{i}"),
        })
        .collect()
}

/// A strategy that answers `a<i>` for inputs `q<i>` unless `i` is in `wrong`.
fn strat(wrong: &'static [usize]) -> Box<dyn Fn(&str) -> String + Send + Sync> {
    Box::new(move |q: &str| {
        let i: usize = q[1..].parse().unwrap_or(0);
        if wrong.contains(&i) {
            "no".into()
        } else {
            format!("a{i}")
        }
    })
}

fn reg() -> Registry {
    let mut r = Registry::new();
    r.add("router", 1, strat(&[5, 6, 7, 8]));
    // Better overall than v1 (fixes 5-8) but breaks 1 and 2, which v1 got right.
    r.add("router", 2, strat(&[1, 2]));
    // Strictly better: fixes 5 and 6, breaks nothing.
    r.add("router", 3, strat(&[7, 8]));
    r
}

#[test]
fn test_learning_001_a_regression_prevents_promotion_of_a_candidate() {
    let s = setup("regress");
    let l = Learning::new(&s, reg());
    l.consent("outcomes", true, T).unwrap();
    let ds = l.add_dataset("qa", "outcomes", &cases(60), T).unwrap();
    // v1 is the baseline.
    l.propose("router", 1, Kind::Routing, "{}", "agent:learner", T)
        .unwrap();
    let e1 = l
        .evaluate("router", 1, &ds.id, Split::Test, "{}", None, T)
        .unwrap();
    l.record_test("router", 1, &e1).unwrap();
    l.approve("router", 1, "owner", T).unwrap();
    l.activate("router", 1, T).unwrap();
    // v2 scores higher overall but breaks cases the baseline got right: it is not promotable.
    l.propose("router", 2, Kind::Routing, "{}", "agent:learner", T)
        .unwrap();
    let e2 = l
        .evaluate("router", 2, &ds.id, Split::All, "{}", Some(1), T)
        .unwrap();
    let r2 = l.eval(&e2).unwrap();
    let r1all = l
        .eval(
            &l.evaluate("router", 1, &ds.id, Split::All, "{}", None, T)
                .unwrap(),
        )
        .unwrap();
    assert!(r2.passed > r1all.passed, "better on average");
    assert_eq!(
        r2.regressions, 2,
        "but it breaks two cases the baseline passed"
    );
    assert_eq!(
        l.record_test("router", 2, &e2).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        l.approve("router", 2, "owner", T).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        l.activate("router", 2, T).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(l.active("router").unwrap(), Some(1));
    // v3 has no regression and is promotable through the same path.
    l.propose("router", 3, Kind::Routing, "{}", "agent:learner", T)
        .unwrap();
    let e3 = l
        .evaluate("router", 3, &ds.id, Split::All, "{}", Some(1), T)
        .unwrap();
    assert_eq!(l.eval(&e3).unwrap().regressions, 0);
    l.record_test("router", 3, &e3).unwrap();
    l.approve("router", 3, "owner", T).unwrap();
    l.activate("router", 3, T + 1).unwrap();
    assert_eq!(l.active("router").unwrap(), Some(3));
}

#[test]
fn test_learning_002_an_evaluation_reproduces_from_the_dataset_hash_and_configuration() {
    let s = setup("repro");
    let l = Learning::new(&s, reg());
    // Nothing is collected without opt-in, and a secret is never collected.
    assert_eq!(
        l.add_dataset("qa", "outcomes", &cases(3), T)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    l.consent("outcomes", true, T).unwrap();
    let key = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
    assert_eq!(
        l.add_dataset(
            "qa",
            "outcomes",
            &[Case {
                input: format!("k {key}"),
                expected: "x".into()
            }],
            T
        )
        .unwrap_err()
        .code,
        ErrorCode::InvalidArgument
    );
    let d1 = l.add_dataset("qa", "outcomes", &cases(60), T).unwrap();
    let again = l.add_dataset("qa", "outcomes", &cases(60), T + 1).unwrap();
    assert_eq!(
        (d1.sha256.as_str(), d1.version),
        (again.sha256.as_str(), 1),
        "the same content is the same version"
    );
    let d2 = l.add_dataset("qa", "outcomes", &cases(61), T + 2).unwrap();
    assert_eq!((d2.version, d1.sha256 == d2.sha256), (2, false));
    // Training, validation and test never overlap, cover everything and are stable.
    let (tr, va, te) = (
        l.split(&d1.id, Split::Train).unwrap(),
        l.split(&d1.id, Split::Validation).unwrap(),
        l.split(&d1.id, Split::Test).unwrap(),
    );
    assert_eq!(tr.len() + va.len() + te.len(), 60);
    assert!(!tr.is_empty() && !va.is_empty() && !te.is_empty());
    for c in &te {
        assert!(!tr.contains(c) && !va.contains(c));
    }
    assert!(va.iter().all(|c| !tr.contains(c)));
    assert_eq!(l.split(&d1.id, Split::Test).unwrap(), te);
    // Evaluate, then reproduce from the stored hash and configuration: same numbers, and a
    // changed configuration or dataset is a different evaluation.
    let e = l
        .evaluate("router", 1, &d1.id, Split::Test, "{\"t\":1}", None, T)
        .unwrap();
    let first = l.eval(&e).unwrap();
    let r = l.reproduce(&e).unwrap();
    assert_eq!(
        (r.passed, r.total, r.regressions),
        (first.passed, first.total, first.regressions)
    );
    assert_ne!(
        e,
        l.evaluate("router", 1, &d1.id, Split::Test, "{\"t\":2}", None, T)
            .unwrap()
    );
    assert_ne!(
        e,
        l.evaluate("router", 1, &d2.id, Split::Test, "{\"t\":1}", None, T)
            .unwrap()
    );
    assert_eq!(
        l.reproduce("ev-nope").unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    // Fine-tuning needs a compatible model and hardware or authorized compute: not available.
    assert_eq!(
        l.fine_tune("m", &d1.id).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
}

#[test]
fn test_learning_003_an_unapproved_candidate_cannot_become_active_and_a_change_can_be_rolled_back()
{
    let s = setup("gov");
    let l = Learning::new(&s, reg());
    l.consent("outcomes", true, T).unwrap();
    let ds = l.add_dataset("qa", "outcomes", &cases(60), T).unwrap();
    // Nothing that touches privileges or security can be a learned strategy.
    assert_eq!(Kind::parse("privilege"), None);
    assert!(l
        .propose(
            "router",
            1,
            Kind::parse("security").unwrap_or(Kind::Routing),
            "{}",
            "agent:x",
            T
        )
        .is_ok());
    let e = l
        .evaluate("router", 1, &ds.id, Split::Test, "{}", None, T)
        .unwrap();
    // Not tested: cannot be approved. Not approved: cannot be active.
    assert_eq!(
        l.approve("router", 1, "owner", T).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        l.activate("router", 1, T).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    l.record_test("router", 1, &e).unwrap();
    // The proposer cannot approve their own change, and neither can anyone but the owner.
    assert_eq!(
        l.approve("router", 1, "agent:x", T).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    l.propose("router", 3, Kind::Routing, "{}", "owner", T)
        .unwrap();
    let e3 = l
        .evaluate("router", 3, &ds.id, Split::Test, "{}", None, T)
        .unwrap();
    l.record_test("router", 3, &e3).unwrap();
    assert_eq!(
        l.approve("router", 3, "owner", T).unwrap_err().code,
        ErrorCode::PermissionDenied,
        "owner proposed it"
    );
    l.approve("router", 1, "owner", T).unwrap();
    l.activate("router", 1, T).unwrap();
    assert_eq!(l.active("router").unwrap(), Some(1));
    // A second version goes live and is rolled back; the first is restored.
    l.propose("router", 2, Kind::Routing, "{}", "agent:x", T)
        .unwrap();
    let e2 = l
        .evaluate("router", 2, &ds.id, Split::Test, "{}", None, T)
        .unwrap();
    l.record_test("router", 2, &e2).unwrap();
    l.approve("router", 2, "owner", T).unwrap();
    l.activate("router", 2, T + 5).unwrap();
    assert_eq!(l.active("router").unwrap(), Some(2));
    assert_eq!(
        l.rollback("router", "agent:x", T + 6).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    l.rollback("router", "owner", T + 6).unwrap();
    assert_eq!(l.active("router").unwrap(), Some(1));
    assert!(
        l.rollback("router", "owner", T + 7).is_err(),
        "nothing earlier to return to"
    );
    // Watching a demonstration needs explicit permission.
    assert_eq!(
        l.observe_demonstration("screen", T).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    l.consent("demonstration:screen", true, T).unwrap();
    assert!(l.observe_demonstration("screen", T).is_ok());
    l.consent("demonstration:screen", false, T + 1).unwrap();
    assert!(l.observe_demonstration("screen", T + 2).is_err());
}

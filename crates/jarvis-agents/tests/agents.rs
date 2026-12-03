//! Agent profiles and factory (REQ-AGENTS-001/002, TEST-AGENTS-001/002).

use jarvis_agents::{profiles, Agents, Kind, Manifest, Policy};
use jarvis_contracts::ErrorCode;
use jarvis_security::policy::Risk;
use jarvis_store::Store;
use jarvis_tools::builtin_catalog;
use std::path::PathBuf;

const NOW: i64 = 1_000;
const HOUR: i64 = 3_600_000;

fn store(tag: &str) -> (Store, PathBuf) {
    let d = std::env::temp_dir().join(format!("jag-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("jarvis.db");
    (Store::open(&p).unwrap(), p)
}

fn m(id: &str, profile: &str, tools: &[&str]) -> Manifest {
    Manifest {
        id: id.into(),
        version: "1.0.0".into(),
        kind: Kind::Permanent,
        profile: profile.into(),
        objective: "do the work".into(),
        tools: tools.iter().map(|t| (*t).into()).collect(),
        context_scope: vec!["project:a".into(), "project:b".into()],
        budget_calls: 10,
        expires_at_ms: None,
        parent: None,
    }
}

fn child(id: &str, parent: &str, tools: &[&str]) -> Manifest {
    let mut c = m(id, "coding", tools);
    c.parent = Some(parent.into());
    c.budget_calls = 3;
    c.kind = Kind::Temporary;
    c.expires_at_ms = Some(NOW + HOUR);
    c.context_scope = vec!["project:a".into()];
    c
}

#[test]
fn test_agents_001_the_registry_exposes_fifteen_profiles_with_explicit_tools_and_scopes() {
    let ps = profiles();
    let names: Vec<&str> = ps.iter().map(|p| p.name).collect();
    assert_eq!(
        names,
        [
            "system",
            "coding",
            "research",
            "automation",
            "productivity",
            "infrastructure",
            "security",
            "data",
            "creative",
            "business",
            "finance",
            "device",
            "monitoring",
            "knowledge",
            "generalist"
        ]
    );
    let cat = builtin_catalog();
    for p in &ps {
        assert!(
            !p.tools.is_empty() && !p.scopes.is_empty(),
            "{} has explicit tools and scopes",
            p.name
        );
        for t in &p.tools {
            let tool = cat
                .iter()
                .find(|c| c.id == *t)
                .unwrap_or_else(|| panic!("{}: unknown tool {t}", p.name));
            for s in &tool.scopes {
                assert!(
                    p.scopes.contains(s),
                    "{}: scope {s} of {t} is listed",
                    p.name
                );
            }
        }
        assert!(!p.tools.iter().any(|t| t.contains('*')), "no wildcard");
    }
    let general = ps.iter().find(|p| p.name == "generalist").unwrap();
    for t in &general.tools {
        assert!(
            cat.iter().find(|c| c.id == *t).unwrap().risk <= Risk::R1,
            "the generalist holds only low-risk tools"
        );
    }
    let sec = ps.iter().find(|p| p.name == "security").unwrap();
    assert!(
        !sec.tools.contains(&"comms.send"),
        "profiles are not all-purpose"
    );
}

#[test]
fn a_manifest_is_validated_strictly() {
    let good = r#"{"schema_version":1,"id":"coder-1","version":"1.0.0","kind":"temporary","profile":"coding","objective":"fix a bug","tools":["fs.list"],"context_scope":["project:a"],"budget_calls":5,"expires_at_ms":5000,"parent":null}"#;
    let man = Manifest::parse(good).unwrap();
    assert_eq!(
        (man.id.as_str(), man.kind, man.budget_calls),
        ("coder-1", Kind::Temporary, 5)
    );
    for (from, to) in [
        ("\"schema_version\":1", "\"schema_version\":2"),
        ("\"coder-1\"", "\"Bad Id\""),
        ("\"temporary\"", "\"forever\""),
        ("\"1.0.0\"", "\"1\""),
        ("\"budget_calls\":5", "\"budget_calls\":-1"),
        ("\"budget_calls\":5", "\"budget_calls\":100000"),
        ("\"fs.list\"", "\"*\""),
        ("\"fix a bug\"", "\"\""),
        ("\"expires_at_ms\":5000,", ""),
        ("\"parent\":null", "\"parent\":null,\"extra\":1"),
    ] {
        assert!(
            Manifest::parse(&good.replacen(from, to, 1)).is_err(),
            "{from} -> {to}"
        );
    }
    let perm = good.replace("\"temporary\"", "\"permanent\"");
    assert!(
        Manifest::parse(&perm).is_err(),
        "a permanent agent has no expiry"
    );
    assert!(Manifest::parse("[]").is_err() && Manifest::parse("nope").is_err());
}

#[test]
fn a_top_level_agent_holds_only_what_its_profile_and_the_policy_allow() {
    let (s, _) = store("top");
    let a = Agents::new(&s, Policy::up_to(Risk::R1));
    let ag = a
        .create(&m("gen", "generalist", &["fs.list", "web.research"]), NOW)
        .unwrap();
    assert_eq!(
        ag.tools.iter().map(String::as_str).collect::<Vec<_>>(),
        ["fs.list", "web.research"]
    );
    // A tool outside the profile, an unknown tool and an unknown profile are refused.
    assert_eq!(
        a.create(&m("g2", "generalist", &["shell.run"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        a.create(&m("g3", "generalist", &["no.such"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        a.create(&m("g4", "wizard", &["fs.list"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    // The profile allows `comms.send` for business, but the policy (up to R1) does not.
    assert_eq!(
        a.create(&m("b1", "business", &["comms.send"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    a.create(&m("b2", "business", &["docs.process", "data.analyze"]), NOW)
        .unwrap();
    // Same id twice.
    assert_eq!(
        a.create(&m("gen", "generalist", &["fs.list"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
}

#[test]
fn test_agents_002_a_child_cannot_hold_more_than_the_intersection_of_parent_and_policy() {
    let (s, _) = store("inter");
    let a = Agents::new(&s, Policy::up_to(Risk::R2));
    // The parent has two tools; the coding profile and the policy would allow more.
    a.create(&m("parent", "coding", &["fs.list", "dev.software"]), NOW)
        .unwrap();
    // Asking for a tool the parent does not hold is refused, even though profile and policy allow it.
    let err = a
        .create(&child("c1", "parent", &["fs.list", "docs.process"]), NOW)
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::PermissionDenied);
    // Asking for what the parent has works, and the child's tools are exactly that subset.
    let c = a
        .create(&child("c2", "parent", &["dev.software"]), NOW)
        .unwrap();
    assert_eq!(c.tools.len(), 1);
    assert!(c.tools.contains("dev.software"));
    // A child cannot widen its context beyond the parent's.
    let mut wide = child("c3", "parent", &["fs.list"]);
    wide.context_scope = vec!["project:a".into(), "project:secret".into()];
    assert_eq!(
        a.create(&wide, NOW).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Authorization at call time follows the effective tools only.
    a.authorize("c2", "dev.software", NOW).unwrap();
    assert_eq!(
        a.authorize("c2", "fs.list", NOW).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        a.authorize("c2", "shell.run", NOW).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        a.authorize("nobody", "fs.list", NOW).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    // A parent that is not an agent, or a parent already retired, cannot have children.
    assert_eq!(
        a.create(&child("c4", "ghost", &["fs.list"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
}

#[test]
fn depth_concurrency_and_budget_are_bounded_and_deterministic() {
    let (s, _) = store("limits");
    let pol = Policy {
        max_depth: 2,
        max_children: 2,
        max_live: 6,
        ..Policy::up_to(Risk::R2)
    };
    let a = Agents::new(&s, pol);
    let mut root = m("root", "coding", &["fs.list"]);
    root.budget_calls = 7;
    a.create(&root, NOW).unwrap();
    // Budget: each child reserves its calls from the parent (3 + 3 of 7), the third does not fit.
    a.create(&child("k1", "root", &["fs.list"]), NOW).unwrap();
    a.create(&child("k2", "root", &["fs.list"]), NOW).unwrap();
    let err = a
        .create(&child("k3", "root", &["fs.list"]), NOW)
        .unwrap_err();
    assert_eq!(
        err.code,
        ErrorCode::ResourceExhausted,
        "two children max, and 7 - 6 = 1 call left"
    );
    assert_eq!(a.get("root", NOW).unwrap().budget_used, 6);
    // Depth: root(0) -> k1(1) -> grand(2) is allowed, one more is not.
    let mut g = child("grand", "k1", &["fs.list"]);
    g.budget_calls = 1;
    a.create(&g, NOW).unwrap();
    let mut too_deep = child("deep", "grand", &["fs.list"]);
    too_deep.budget_calls = 0;
    assert_eq!(
        a.create(&too_deep, NOW).unwrap_err().code,
        ErrorCode::ResourceExhausted
    );
    // Total live agents are bounded: 4 now (root, k1, k2, grand), fill to 6 then refuse.
    for i in 0..2 {
        let mut x = m(&format!("solo{i}"), "generalist", &["fs.list"]);
        x.budget_calls = 1;
        a.create(&x, NOW).unwrap();
    }
    let mut x = m("solo9", "generalist", &["fs.list"]);
    x.budget_calls = 1;
    assert_eq!(
        a.create(&x, NOW).unwrap_err().code,
        ErrorCode::ResourceExhausted
    );
}

#[test]
fn a_call_budget_is_enforced_and_an_expired_agent_is_refused() {
    let (s, _) = store("expiry");
    let a = Agents::new(&s, Policy::up_to(Risk::R2));
    let mut t = m("temp", "coding", &["fs.list"]);
    t.kind = Kind::Temporary;
    t.expires_at_ms = Some(NOW + 100);
    t.budget_calls = 2;
    a.create(&t, NOW).unwrap();
    a.authorize("temp", "fs.list", NOW).unwrap();
    a.authorize("temp", "fs.list", NOW + 50).unwrap();
    assert_eq!(
        a.authorize("temp", "fs.list", NOW + 60).unwrap_err().code,
        ErrorCode::ResourceExhausted,
        "third call exceeds the budget"
    );
    let mut u = t.clone();
    u.id = "temp2".into();
    a.create(&u, NOW).unwrap();
    assert_eq!(
        a.authorize("temp2", "fs.list", NOW + 101).unwrap_err().code,
        ErrorCode::DeadlineExceeded
    );
    assert_eq!(
        a.get("temp2", NOW + 101).unwrap_err().code,
        ErrorCode::DeadlineExceeded
    );
    // A temporary agent cannot live longer than the policy allows, nor longer than its parent.
    let mut long = t.clone();
    long.id = "long".into();
    long.expires_at_ms = Some(NOW + 48 * HOUR);
    assert_eq!(
        a.create(&long, NOW).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    let mut p = m("pp", "coding", &["fs.list"]);
    p.kind = Kind::Temporary;
    p.expires_at_ms = Some(NOW + HOUR);
    a.create(&p, NOW).unwrap();
    let mut c = child("cc", "pp", &["fs.list"]);
    c.expires_at_ms = Some(NOW + 2 * HOUR);
    assert_eq!(
        a.create(&c, NOW).unwrap_err().code,
        ErrorCode::InvalidArgument,
        "a child cannot outlive its parent"
    );
    let mut past = t.clone();
    past.id = "past".into();
    past.expires_at_ms = Some(NOW - 1);
    assert!(a.create(&past, NOW).is_err());
}

#[test]
fn retiring_an_agent_retires_its_descendants_and_a_permanent_agent_survives_a_restart() {
    let (s, path) = store("retire");
    {
        let a = Agents::new(&s, Policy::up_to(Risk::R2));
        a.create(&m("boss", "coding", &["fs.list"]), NOW).unwrap();
        a.create(&child("mid", "boss", &["fs.list"]), NOW).unwrap();
        let mut g = child("leaf", "mid", &["fs.list"]);
        g.budget_calls = 1;
        a.create(&g, NOW).unwrap();
        a.create(&m("other", "generalist", &["fs.list"]), NOW)
            .unwrap();
    }
    drop(s);
    let s = Store::open(&path).unwrap();
    let a = Agents::new(&s, Policy::up_to(Risk::R2));
    assert_eq!(
        a.get("boss", NOW).unwrap().profile,
        "coding",
        "it was stored"
    );
    assert_eq!(a.retire("mid").unwrap(), 2, "mid and its leaf");
    for id in ["mid", "leaf"] {
        assert_eq!(
            a.authorize(id, "fs.list", NOW).unwrap_err().code,
            ErrorCode::PermissionDenied,
            "{id} is retired"
        );
    }
    a.authorize("boss", "fs.list", NOW).unwrap();
    a.authorize("other", "fs.list", NOW).unwrap();
    assert_eq!(
        a.retire("mid").unwrap(),
        0,
        "retiring twice changes nothing"
    );
    assert_eq!(
        a.create(&child("late", "mid", &["fs.list"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument,
        "no children for a retired agent"
    );
}

#[test]
fn each_limit_holds_on_its_own() {
    // Children count with plenty of budget.
    let (s, _) = store("kids");
    let a = Agents::new(
        &s,
        Policy {
            max_children: 2,
            ..Policy::up_to(Risk::R2)
        },
    );
    let mut root = m("root", "coding", &["fs.list"]);
    root.budget_calls = 100;
    a.create(&root, NOW).unwrap();
    for i in 0..2 {
        let mut c = child(&format!("c{i}"), "root", &["fs.list"]);
        c.budget_calls = 1;
        a.create(&c, NOW).unwrap();
    }
    let mut c = child("c9", "root", &["fs.list"]);
    c.budget_calls = 1;
    assert_eq!(
        a.create(&c, NOW).unwrap_err().code,
        ErrorCode::ResourceExhausted
    );
    // Budget with few children.
    let (s, _) = store("budget");
    let a = Agents::new(&s, Policy::up_to(Risk::R2));
    let mut root = m("root", "coding", &["fs.list"]);
    root.budget_calls = 5;
    a.create(&root, NOW).unwrap();
    a.create(&child("c0", "root", &["fs.list"]), NOW).unwrap(); // 3 of 5
    assert_eq!(
        a.create(&child("c1", "root", &["fs.list"]), NOW)
            .unwrap_err()
            .code,
        ErrorCode::ResourceExhausted
    );
    // A permanent child of a temporary parent would outlive it.
    let mut tp = m("tp", "coding", &["fs.list"]);
    tp.kind = Kind::Temporary;
    tp.expires_at_ms = Some(NOW + HOUR);
    a.create(&tp, NOW).unwrap();
    let mut perm = child("perm", "tp", &["fs.list"]);
    perm.kind = Kind::Permanent;
    perm.expires_at_ms = None;
    perm.budget_calls = 1;
    assert_eq!(
        a.create(&perm, NOW).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    // Tools and context are separate checks: a child may not add either one on its own.
    let mut only_ctx = child("oc", "tp", &["fs.list"]);
    only_ctx.context_scope = vec!["project:zzz".into()];
    only_ctx.budget_calls = 1;
    assert_eq!(
        a.create(&only_ctx, NOW).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    let mut only_tools = child("ot", "tp", &["docs.process"]);
    only_tools.budget_calls = 1;
    assert_eq!(
        a.create(&only_tools, NOW).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Expiry on a call (not only on `get`).
    let mut e = child("exp", "tp", &["fs.list"]);
    e.expires_at_ms = Some(NOW + 10);
    e.budget_calls = 1;
    a.create(&e, NOW).unwrap();
    assert_eq!(
        a.authorize("exp", "fs.list", NOW + 10).unwrap_err().code,
        ErrorCode::DeadlineExceeded
    );
}

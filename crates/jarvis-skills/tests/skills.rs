//! Tool quarantine and skills (REQ-TOOLS-SKILLS-003, TEST-TOOLS-SKILLS-003).

use jarvis_contracts::ErrorCode;
use jarvis_privacy::classify::Classifier;
use jarvis_security::policy::{Engine, Grant, Provenance};
use jarvis_skills::{Demo, Quarantine, Skills, State};
use jarvis_store::Store;
use jarvis_tools::{builtin, Call, Executor};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

const NOW: i64 = 1_000;
const H1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const H2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn setup(tag: &str) -> (Store, PathBuf) {
    let d = std::env::temp_dir().join(format!("jsk-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    (
        Store::open(&d.join("jarvis.db")).unwrap(),
        std::fs::canonicalize(&d).unwrap(),
    )
}

fn manifest(id: &str) -> String {
    json!({"id": id, "version": "1.0.0", "category": "data_analysis", "risk": "R1", "effects": "read",
        "scopes": ["data_analysis:read"], "timeout_ms": 1000, "status": "planned",
        "input_schema": {"type":"object","additionalProperties":false,"properties":{"n":{"type":"integer"}},"required":["n"]},
        "output_schema": {"type":"object","additionalProperties":false,"properties":{"twice":{"type":"integer"}},"required":["twice"]}})
    .to_string()
}

struct Twice;
impl Executor for Twice {
    fn run(&self, input: &Value, _p: &HashMap<String, PathBuf>) -> Result<Value, String> {
        Ok(json!({"twice": input["n"].as_i64().unwrap_or(0) * 2}))
    }
}

fn err_code<T>(r: Result<T, jarvis_contracts::JarvisError>) -> ErrorCode {
    r.err().expect("expected an error").code
}

#[test]
fn test_tools_skills_003_a_new_tool_is_quarantined_until_reviewed_tested_and_approved() {
    let (s, root) = setup("quarantine");
    let q = Quarantine::new(&s);
    let mut reg = builtin(std::slice::from_ref(&root)).unwrap();
    q.submit(&manifest("data.double"), H1, "tool-builder", &reg, NOW)
        .unwrap();
    assert_eq!(q.state("data.double").unwrap(), Some(State::Quarantined));
    // Nothing is usable yet: not registered, and activation is refused.
    assert_eq!(
        err_code(q.activate_into("data.double", &mut reg, Arc::new(Twice))),
        ErrorCode::PermissionDenied
    );
    let engine = Engine::new();
    let call = Call {
        actor: "agent".into(),
        tool: "data.double".into(),
        args: json!({"n": 2}),
        provenance: Provenance::Trusted,
        context: BTreeSet::new(),
    };
    assert_eq!(
        err_code(reg.dispatch(&engine, &call, NOW)),
        ErrorCode::InvalidArgument,
        "unknown tool"
    );
    // Approval needs a review and a passing test, in any order, each on the current source.
    assert_eq!(
        err_code(q.approve("data.double", "owner", NOW)),
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        err_code(q.review("data.double", "tool-builder", true, H1, NOW)),
        ErrorCode::PermissionDenied,
        "no self-review"
    );
    q.review("data.double", "owner", true, H1, NOW).unwrap();
    let e = q.approve("data.double", "owner", NOW).unwrap_err();
    assert!(e.message.contains("not tested"), "{}", e.message);
    q.record_test("data.double", false, H1, NOW).unwrap();
    assert_eq!(
        err_code(q.approve("data.double", "owner", NOW)),
        ErrorCode::PermissionDenied,
        "a failed test does not count"
    );
    q.record_test("data.double", true, H1, NOW).unwrap();
    assert_eq!(
        err_code(q.approve("data.double", "agent-7", NOW)),
        ErrorCode::PermissionDenied,
        "only the owner approves"
    );
    assert_eq!(q.state("data.double").unwrap(), Some(State::Quarantined));
    q.approve("data.double", "owner", NOW).unwrap();
    assert_eq!(q.state("data.double").unwrap(), Some(State::Active));
    // Only now can it be registered and called, with exactly the manifest that was submitted.
    q.activate_into("data.double", &mut reg, Arc::new(Twice))
        .unwrap();
    let m = reg
        .manifests()
        .into_iter()
        .find(|m| m.id == "data.double")
        .unwrap()
        .clone();
    assert_eq!(
        (m.risk, m.scopes.clone()),
        (
            jarvis_security::policy::Risk::R1,
            vec!["data_analysis:read".to_string()]
        )
    );
    let mut engine = Engine::new();
    for sp in reg.specs() {
        engine.register(sp);
    }
    engine.grant(Grant {
        actor: "agent".into(),
        tool: "data.double".into(),
        scope: "/".into(),
        expires_at_ms: 10_000,
        required_context: vec![],
    });
    assert_eq!(
        reg.dispatch(&engine, &call, NOW).unwrap().data,
        json!({"twice": 4})
    );
}

#[test]
fn a_review_or_test_counts_only_for_the_source_it_was_recorded_against() {
    let (s, root) = setup("stale");
    let q = Quarantine::new(&s);
    let mut reg = builtin(std::slice::from_ref(&root)).unwrap();
    q.submit(&manifest("data.double"), H1, "tool-builder", &reg, NOW)
        .unwrap();
    // A review or test of other source is refused outright.
    assert_eq!(
        err_code(q.review("data.double", "owner", true, H2, NOW)),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        err_code(q.record_test("data.double", true, H2, NOW)),
        ErrorCode::InvalidArgument
    );
    q.review("data.double", "owner", true, H1, NOW).unwrap();
    q.record_test("data.double", true, H1, NOW).unwrap();
    // The tool builder changes the code: review and test are void and approval is refused again.
    q.revise("data.double", H2, NOW).unwrap();
    assert_eq!(q.state("data.double").unwrap(), Some(State::Quarantined));
    assert_eq!(
        err_code(q.approve("data.double", "owner", NOW)),
        ErrorCode::PermissionDenied
    );
    q.review("data.double", "owner", true, H2, NOW).unwrap();
    q.record_test("data.double", true, H2, NOW).unwrap();
    q.approve("data.double", "owner", NOW).unwrap();
    // Revising an active tool takes it out of service until the whole cycle is done again.
    q.revise("data.double", H1, NOW).unwrap();
    assert_eq!(q.state("data.double").unwrap(), Some(State::Quarantined));
    assert_eq!(
        err_code(q.activate_into("data.double", &mut reg, Arc::new(Twice))),
        ErrorCode::PermissionDenied
    );
    // A rejected review blocks approval, and a rejected candidate stays rejected.
    q.review("data.double", "owner", false, H1, NOW).unwrap();
    q.record_test("data.double", true, H1, NOW).unwrap();
    assert_eq!(
        err_code(q.approve("data.double", "owner", NOW)),
        ErrorCode::PermissionDenied
    );
    q.reject("data.double", "owner", NOW).unwrap();
    assert_eq!(q.state("data.double").unwrap(), Some(State::Rejected));
    assert_eq!(
        err_code(q.approve("data.double", "owner", NOW)),
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        err_code(q.reject("data.double", "agent-1", NOW)),
        ErrorCode::PermissionDenied
    );
}

#[test]
fn a_candidate_cannot_shadow_a_real_tool_or_declare_itself_implemented() {
    let (s, root) = setup("submit");
    let q = Quarantine::new(&s);
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    assert_eq!(
        err_code(q.submit(&manifest("fs.list"), H1, "b", &reg, NOW)),
        ErrorCode::InvalidArgument,
        "an existing tool id"
    );
    assert_eq!(
        err_code(q.submit(
            &manifest("data.double").replace("planned", "implemented"),
            H1,
            "b",
            &reg,
            NOW
        )),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        err_code(q.submit("not json", H1, "b", &reg, NOW)),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        err_code(q.submit(&manifest("data.double"), "short", "b", &reg, NOW)),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        err_code(q.submit(&manifest("data.double"), H1, "", &reg, NOW)),
        ErrorCode::InvalidArgument
    );
    q.submit(&manifest("data.double"), H1, "b", &reg, NOW)
        .unwrap();
    assert_eq!(
        err_code(q.submit(&manifest("data.double"), H1, "b", &reg, NOW)),
        ErrorCode::InvalidArgument,
        "already a candidate"
    );
    assert_eq!(q.state("nothing.here").unwrap(), None);
    assert_eq!(
        err_code(q.review("nothing.here", "owner", true, H1, NOW)),
        ErrorCode::InvalidArgument
    );
}

fn skill(id: &str, version: &str, steps: Value) -> String {
    json!({"id": id, "version": version, "steps": steps}).to_string()
}

#[test]
fn test_tools_skills_003_skills_compose_validated_tools_and_are_never_active_without_a_test_and_the_owner(
) {
    let (s, root) = setup("skills");
    let sk = Skills::new(&s);
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let dir = root.to_string_lossy().to_string();
    let good = skill(
        "tidy-up",
        "1.0.0",
        json!([{"tool": "fs.list", "args": {"path": dir}}]),
    );
    sk.define(&good, &reg, NOW).unwrap();
    // A definition is refused when a step is not a catalog tool, does not match the tool's input
    // schema, the list is empty or too long, or the version already exists.
    for bad in [
        skill("a-skill", "1.0.0", json!([{"tool": "no.such", "args": {}}])),
        skill(
            "a-skill",
            "1.0.0",
            json!([{"tool": "fs.list", "args": {"path": 5}}]),
        ),
        skill(
            "a-skill",
            "1.0.0",
            json!([{"tool": "fs.list", "args": {"path": "/x", "extra": 1}}]),
        ),
        skill("a-skill", "1.0.0", json!([])),
        skill(
            "a-skill",
            "1.0.0",
            Value::Array(
                (0..21)
                    .map(|_| json!({"tool":"fs.list","args":{"path":"/x"}}))
                    .collect(),
            ),
        ),
        skill(
            "Bad Id",
            "1.0.0",
            json!([{"tool": "fs.list", "args": {"path": "/x"}}]),
        ),
        skill(
            "a-skill",
            "one",
            json!([{"tool": "fs.list", "args": {"path": "/x"}}]),
        ),
        good.clone(),
    ] {
        assert_eq!(
            err_code(sk.define(&bad, &reg, NOW)),
            ErrorCode::InvalidArgument,
            "{bad}"
        );
    }
    // Not active, so not plannable, until it has a passing test and the owner's approval.
    assert!(sk.active("tidy-up").unwrap().is_none());
    assert_eq!(
        err_code(sk.plan("tidy-up", &reg)),
        ErrorCode::PermissionDenied
    );
    assert_eq!(
        err_code(sk.approve("tidy-up", "1.0.0", "owner", NOW)),
        ErrorCode::PermissionDenied,
        "no test yet"
    );
    sk.record_test("tidy-up", "1.0.0", false, NOW).unwrap();
    assert_eq!(
        err_code(sk.approve("tidy-up", "1.0.0", "owner", NOW)),
        ErrorCode::PermissionDenied,
        "a failed test"
    );
    sk.record_test("tidy-up", "1.0.0", true, NOW).unwrap();
    assert_eq!(
        err_code(sk.approve("tidy-up", "1.0.0", "agent-3", NOW)),
        ErrorCode::PermissionDenied,
        "only the owner"
    );
    assert!(sk.active("tidy-up").unwrap().is_none());
    sk.approve("tidy-up", "1.0.0", "owner", NOW).unwrap();
    let plan = sk.plan("tidy-up", &reg).unwrap();
    assert_eq!(plan.len(), 1);
    assert_eq!(
        (plan[0].tool.as_str(), plan[0].args["path"].as_str()),
        ("fs.list", Some(dir.as_str()))
    );
    // A new version is a draft; the old one stays active until the new one is approved, then retires.
    let v2 = skill(
        "tidy-up",
        "1.1.0",
        json!([{"tool": "fs.list", "args": {"path": dir}}, {"tool": "docs.process", "args": {}}]),
    );
    sk.define(&v2, &reg, NOW).unwrap();
    assert_eq!(sk.active("tidy-up").unwrap().unwrap().version, "1.0.0");
    sk.record_test("tidy-up", "1.1.0", true, NOW).unwrap();
    sk.approve("tidy-up", "1.1.0", "owner", NOW).unwrap();
    assert_eq!(sk.active("tidy-up").unwrap().unwrap().version, "1.1.0");
    assert_eq!(sk.plan("tidy-up", &reg).unwrap().len(), 2);
    assert_eq!(
        err_code(sk.record_test("tidy-up", "9.9.9", true, NOW)),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn learning_from_a_demonstration_needs_consent_redacts_secrets_and_still_needs_a_test_and_approval()
{
    let (s, root) = setup("learn");
    let sk = Skills::new(&s);
    let reg = builtin(std::slice::from_ref(&root)).unwrap();
    let dir = root.to_string_lossy().to_string();
    let token = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    let steps = vec![
        ("fs.list".to_string(), json!({"path": dir})),
        ("api.call".to_string(), json!({})),
    ];
    // Without the owner's opt-in nothing is learned or stored.
    assert_eq!(
        err_code(sk.from_demonstration(
            &Demo {
                consent: false,
                id: "learned",
                version: "1.0.0",
                steps: &steps,
                classifier: &Classifier::default()
            },
            &reg,
            NOW
        )),
        ErrorCode::PermissionDenied
    );
    let n: i64 = s
        .read(|c| c.query_row("SELECT COUNT(*) FROM skills", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(n, 0);
    // A demonstration that contains a secret in an argument: the secret never reaches the database.
    let (mut cls, mut with_secret) = (Classifier::default(), steps.clone());
    cls.register_canary("hunter2-hunter2");
    with_secret[1].1 = json!({});
    with_secret.push((
        "fs.list".to_string(),
        json!({"path": format!("{dir}/{token}")}),
    ));
    with_secret.push((
        "fs.list".to_string(),
        json!({"path": format!("{dir}/hunter2-hunter2")}),
    ));
    // These paths do not exist, but a skill is a recipe: only the schema is checked at definition.
    let out = sk
        .from_demonstration(
            &Demo {
                consent: true,
                id: "learned",
                version: "1.0.0",
                steps: &with_secret,
                classifier: &cls,
            },
            &reg,
            NOW,
        )
        .unwrap();
    assert!(out.redactions >= 2, "{}", out.redactions);
    let stored: String = s
        .read(|c| {
            c.query_row("SELECT steps FROM skills WHERE id='learned'", [], |r| {
                r.get(0)
            })
        })
        .unwrap();
    assert!(
        !stored.contains(&token) && !stored.contains("hunter2"),
        "{stored}"
    );
    let learned: i64 = s
        .read(|c| {
            c.query_row("SELECT learned FROM skills WHERE id='learned'", [], |r| {
                r.get(0)
            })
        })
        .unwrap();
    assert_eq!(learned, 1);
    // It is only a draft: it takes the same test and the owner's approval as any skill.
    assert!(sk.active("learned").unwrap().is_none());
    assert_eq!(
        err_code(sk.approve("learned", "1.0.0", "owner", NOW)),
        ErrorCode::PermissionDenied
    );
    sk.record_test("learned", "1.0.0", true, NOW).unwrap();
    sk.approve("learned", "1.0.0", "owner", NOW).unwrap();
    assert!(sk.active("learned").unwrap().unwrap().learned);
    // A demonstration with an invalid step is refused as a whole.
    let bad = vec![("no.such".to_string(), json!({}))];
    assert_eq!(
        err_code(sk.from_demonstration(
            &Demo {
                consent: true,
                id: "bad",
                version: "1.0.0",
                steps: &bad,
                classifier: &Classifier::default()
            },
            &reg,
            NOW
        )),
        ErrorCode::InvalidArgument
    );
}

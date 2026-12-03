use crate::{denied, invalid, tx, OWNER};
use jarvis_contracts::JarvisError;
use jarvis_privacy::Classifier;
use jarvis_store::Store;
use jarvis_tools::schema::validate;
use jarvis_tools::Registry;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

const MAX_STEPS: usize = 20;
const MAX_SKILL_BYTES: usize = 64 * 1024;

type Step = (String, Value);

/// A skill version ready to be stored.
struct Draft<'x> {
    id: &'x str,
    version: &'x str,
    steps: &'x [Step],
    learned: bool,
    redactions: usize,
}

/// A demonstration the owner agreed to learn from.
pub struct Demo<'x> {
    pub consent: bool,
    pub id: &'x str,
    pub version: &'x str,
    pub steps: &'x [Step],
    pub classifier: &'x Classifier,
}

pub struct Skills<'a> {
    store: &'a Store,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRow {
    pub id: String,
    pub version: String,
    pub learned: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlannedStep {
    pub tool: String,
    pub args: Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Demonstration {
    pub redactions: usize,
}

fn id_ok(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
}

fn version_ok(s: &str) -> bool {
    let p: Vec<&str> = s.split('.').collect();
    p.len() == 3
        && p.iter()
            .all(|x| !x.is_empty() && x.len() <= 9 && x.bytes().all(|b| b.is_ascii_digit()))
}

/// Every step is a catalog tool and its fixed arguments satisfy that tool's input schema.
fn check_steps(steps: &[Step], registry: &Registry) -> Result<(), JarvisError> {
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(invalid("a skill has between 1 and 20 steps"));
    }
    let manifests = registry.manifests();
    for (tool, args) in steps {
        let m = manifests
            .iter()
            .find(|m| &m.id == tool)
            .ok_or_else(|| invalid("a step names a tool that is not in the catalog"))?;
        validate(&m.input_schema, args)
            .map_err(|_| invalid("a step's arguments do not match the tool's input schema"))?;
    }
    Ok(())
}

fn parse(text: &str) -> Result<(String, String, Vec<Step>), JarvisError> {
    if text.len() > MAX_SKILL_BYTES {
        return Err(invalid("skill is too large"));
    }
    let v: Value = serde_json::from_str(text).map_err(|_| invalid("skill is not JSON"))?;
    let o = v
        .as_object()
        .ok_or_else(|| invalid("skill must be an object"))?;
    if o.keys()
        .any(|k| !matches!(k.as_str(), "id" | "version" | "steps"))
    {
        return Err(invalid("unknown skill field"));
    }
    let s = |k: &str| {
        o.get(k)
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("id, version and steps are required"))
    };
    let (id, version) = (s("id")?, s("version")?);
    let arr = o
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("id, version and steps are required"))?;
    let mut steps = Vec::new();
    for st in arr {
        let so = st
            .as_object()
            .ok_or_else(|| invalid("a step must be an object"))?;
        if so.keys().any(|k| !matches!(k.as_str(), "tool" | "args")) {
            return Err(invalid("unknown step field"));
        }
        let tool = so
            .get("tool")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid("a step needs a tool"))?;
        let args = so.get("args").cloned().unwrap_or_else(|| json!({}));
        steps.push((tool.to_string(), args));
    }
    Ok((id.to_string(), version.to_string(), steps))
}

fn redact_value(v: &Value, c: &Classifier, n: &mut usize) -> Value {
    match v {
        Value::String(s) => {
            let (out, k) = c.redact(s);
            *n += k;
            Value::String(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| redact_value(x, c, n)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), redact_value(x, c, n)))
                .collect(),
        ),
        other => other.clone(),
    }
}

impl<'a> Skills<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    fn insert(&self, d: &Draft<'_>, registry: &Registry, now: i64) -> Result<(), JarvisError> {
        let Draft {
            id,
            version,
            steps,
            learned,
            redactions,
        } = *d;
        if !id_ok(id) || !version_ok(version) {
            return Err(invalid("invalid skill id or version"));
        }
        check_steps(steps, registry)?;
        let body = Value::Array(
            steps
                .iter()
                .map(|(t, a)| json!({"tool": t, "args": a}))
                .collect(),
        )
        .to_string();
        tx(self.store, |t| {
            let exists: Option<i64> = t
                .query_row(
                    "SELECT 1 FROM skills WHERE id=?1 AND version=?2",
                    params![id, version],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_some() {
                return Ok(Err(invalid("that skill version already exists")));
            }
            t.execute(
                "INSERT INTO skills(id, version, steps, state, learned, redactions, created_at)
                 VALUES(?1,?2,?3,'DRAFT',?4,?5,?6)",
                params![
                    id,
                    version,
                    body,
                    i64::from(learned),
                    redactions as i64,
                    now
                ],
            )?;
            Ok(Ok(()))
        })
    }

    /// Define a new immutable version. It starts as a draft and cannot be planned yet.
    pub fn define(&self, text: &str, registry: &Registry, now: i64) -> Result<(), JarvisError> {
        let (id, version, steps) = parse(text)?;
        self.insert(
            &Draft {
                id: &id,
                version: &version,
                steps: &steps,
                learned: false,
                redactions: 0,
            },
            registry,
            now,
        )
    }

    /// Turn an opt-in demonstration into a draft skill. Without consent nothing is read or stored;
    /// string arguments are redacted before they are validated or written.
    pub fn from_demonstration(
        &self,
        demo: &Demo<'_>,
        registry: &Registry,
        now: i64,
    ) -> Result<Demonstration, JarvisError> {
        if !demo.consent {
            return Err(denied(
                "learning from a demonstration needs the owner's opt-in",
            ));
        }
        let mut n = 0;
        let clean: Vec<Step> = demo
            .steps
            .iter()
            .map(|(t, a)| (t.clone(), redact_value(a, demo.classifier, &mut n)))
            .collect();
        self.insert(
            &Draft {
                id: demo.id,
                version: demo.version,
                steps: &clean,
                learned: true,
                redactions: n,
            },
            registry,
            now,
        )?;
        Ok(Demonstration { redactions: n })
    }

    pub fn record_test(
        &self,
        id: &str,
        version: &str,
        passed: bool,
        _now: i64,
    ) -> Result<(), JarvisError> {
        tx(self.store, |t| {
            let n = t.execute(
                "UPDATE skills SET test_passed=?3 WHERE id=?1 AND version=?2 AND state='DRAFT'",
                params![id, version, i64::from(passed)],
            )?;
            Ok(if n == 1 {
                Ok(())
            } else {
                Err(invalid("no such draft skill version"))
            })
        })
    }

    /// Owner only, and only for a draft whose test passed. The version it replaces is retired.
    pub fn approve(
        &self,
        id: &str,
        version: &str,
        approver: &str,
        _now: i64,
    ) -> Result<(), JarvisError> {
        tx(self.store, |t| {
            let row: Option<(String, Option<i64>)> = t
                .query_row(
                    "SELECT state, test_passed FROM skills WHERE id=?1 AND version=?2",
                    params![id, version],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((state, passed)) = row else {
                return Ok(Err(invalid("no such skill version")));
            };
            if approver != OWNER {
                return Ok(Err(denied("only the owner approves a skill")));
            }
            if state != "DRAFT" || passed != Some(1) {
                return Ok(Err(denied("a skill needs a passing test before approval")));
            }
            t.execute(
                "UPDATE skills SET state='RETIRED' WHERE id=?1 AND state='ACTIVE'",
                [id],
            )?;
            t.execute(
                "UPDATE skills SET state='ACTIVE', approved_by=?3 WHERE id=?1 AND version=?2",
                params![id, version, approver],
            )?;
            Ok(Ok(()))
        })
    }

    pub fn active(&self, id: &str) -> Result<Option<SkillRow>, JarvisError> {
        self.store.read(|c| {
            c.query_row(
                "SELECT id, version, learned FROM skills WHERE id=?1 AND state='ACTIVE'",
                [id],
                |r| {
                    Ok(SkillRow {
                        id: r.get(0)?,
                        version: r.get(1)?,
                        learned: r.get::<_, i64>(2)? == 1,
                    })
                },
            )
            .optional()
        })
    }

    /// The steps of the active version, checked again against the registry as it is now.
    pub fn plan(&self, id: &str, registry: &Registry) -> Result<Vec<PlannedStep>, JarvisError> {
        let body: Option<String> = self.store.read(|c| {
            c.query_row(
                "SELECT steps FROM skills WHERE id=?1 AND state='ACTIVE'",
                [id],
                |r| r.get(0),
            )
            .optional()
        })?;
        let body = body.ok_or_else(|| denied("skill is not active"))?;
        let v: Value =
            serde_json::from_str(&body).map_err(|_| invalid("stored skill is unreadable"))?;
        let steps: Vec<Step> = v
            .as_array()
            .ok_or_else(|| invalid("stored skill is unreadable"))?
            .iter()
            .map(|s| {
                (
                    s["tool"].as_str().unwrap_or("").to_string(),
                    s["args"].clone(),
                )
            })
            .collect();
        check_steps(&steps, registry)?;
        Ok(steps
            .into_iter()
            .map(|(tool, args)| PlannedStep { tool, args })
            .collect())
    }
}

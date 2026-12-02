//! Structured plans: goal, constraints, steps with dependencies, alternatives and verification
//! predicates. A plan comes from a model as JSON, but **provenance is never taken from the model**:
//! each action is classified here from the owner's own message, and everything else is untrusted.

use crate::perception::{Impact, Intent, Perception};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::policy::Provenance;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_STEPS: usize = 16;
pub const MAX_ALTERNATIVES: usize = 3;
const MAX_TEXT: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub tool: String,
    pub resource: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub action: Action,
    pub provenance: Provenance,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Predicate {
    Succeeded,
    OutputContains(String),
    OutputNonEmpty,
}

impl Predicate {
    pub fn holds(&self, output: &str) -> bool {
        match self {
            Self::Succeeded => true,
            Self::OutputContains(s) => output.contains(s.as_str()),
            Self::OutputNonEmpty => !output.trim().is_empty(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Step {
    pub id: String,
    /// The preferred action first, then alternatives, each gated on its own.
    pub candidates: Vec<Candidate>,
    pub depends_on: Vec<String>,
    pub verify: Predicate,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub goal: String,
    pub constraints: Vec<String>,
    /// In an order that respects the dependencies.
    pub steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAction {
    tool: String,
    resource: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVerify {
    kind: String,
    #[serde(default)]
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    id: String,
    tool: String,
    resource: String,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    alternatives: Vec<RawAction>,
    verify: Option<RawVerify>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPlan {
    goal: String,
    #[serde(default)]
    constraints: Vec<String>,
    steps: Vec<RawStep>,
}

/// What decides whether an action is the owner's own: their message and which tools serve which verbs.
pub struct Origin<'a> {
    pub owner_text: &'a str,
    pub perception: &'a Perception,
    /// Tool name to the verbs (any language) that ask for it.
    pub tool_verbs: &'a BTreeMap<String, Vec<String>>,
}

impl Origin<'_> {
    /// `Owner` only if the owner named this very resource and asked for this kind of action;
    /// anything a model or a document added is `Untrusted`.
    pub fn classify(&self, a: &Action) -> Provenance {
        let asked = match &self.perception.intent {
            Intent::Action { verb, .. } => self
                .tool_verbs
                .get(&a.tool)
                .is_some_and(|vs| vs.iter().any(|v| v == verb)),
            _ => false,
        };
        let named = !a.resource.is_empty() && self.owner_text.contains(a.resource.as_str());
        if asked && named {
            Provenance::Owner
        } else {
            Provenance::Untrusted
        }
    }
}

fn bad(m: impl Into<String>) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn text_ok(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= MAX_TEXT && !s.chars().any(char::is_control)
}

fn action(a: RawAction) -> Result<Action, JarvisError> {
    if !text_ok(&a.tool) || !text_ok(&a.resource) {
        return Err(bad(
            "a plan action has an empty, oversized or control-character field",
        ));
    }
    Ok(Action {
        tool: a.tool,
        resource: a.resource,
    })
}

impl Plan {
    /// Parse and validate a model's plan. Unknown fields (a model trying to set its own
    /// `provenance` or `approved`) are refused.
    pub fn from_model(json: &str, origin: &Origin<'_>) -> Result<Self, JarvisError> {
        let raw: RawPlan =
            serde_json::from_str(json).map_err(|e| bad(format!("plan is not valid: {e}")))?;
        if raw.steps.is_empty() || raw.steps.len() > MAX_STEPS {
            return Err(bad(format!("a plan needs 1 to {MAX_STEPS} steps")));
        }
        if !text_ok(&raw.goal)
            || raw.constraints.len() > 8
            || !raw.constraints.iter().all(|c| text_ok(c))
        {
            return Err(bad("plan goal or constraints are invalid"));
        }
        let mut seen = BTreeSet::new();
        let mut steps = vec![];
        for s in raw.steps {
            if !text_ok(&s.id) || !seen.insert(s.id.clone()) {
                return Err(bad("step ids must be unique and non-empty"));
            }
            if s.alternatives.len() > MAX_ALTERNATIVES {
                return Err(bad("too many alternatives"));
            }
            let verify = match s.verify {
                None => Predicate::Succeeded,
                Some(v) => match v.kind.as_str() {
                    "succeeded" => Predicate::Succeeded,
                    "non_empty" => Predicate::OutputNonEmpty,
                    "contains" if text_ok(&v.value) => Predicate::OutputContains(v.value),
                    _ => return Err(bad("unknown verification predicate")),
                },
            };
            let mut candidates = vec![];
            for a in std::iter::once(RawAction {
                tool: s.tool,
                resource: s.resource,
            })
            .chain(s.alternatives)
            {
                let a = action(a)?;
                candidates.push(Candidate {
                    provenance: origin.classify(&a),
                    action: a,
                });
            }
            steps.push(Step {
                id: s.id,
                candidates,
                depends_on: s.depends_on,
                verify,
            });
        }
        let steps = order(steps)?;
        Ok(Self {
            goal: raw.goal,
            constraints: raw.constraints,
            steps,
        })
    }
}

/// Dependency order (stable); refuses unknown dependencies and cycles.
fn order(steps: Vec<Step>) -> Result<Vec<Step>, JarvisError> {
    let ids: BTreeSet<&str> = steps.iter().map(|s| s.id.as_str()).collect();
    if steps.iter().any(|s| {
        s.depends_on
            .iter()
            .any(|d| !ids.contains(d.as_str()) || *d == s.id)
    }) {
        return Err(bad("a step depends on an unknown step or on itself"));
    }
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<Step> = vec![];
    let mut rest = steps;
    while !rest.is_empty() {
        let (ready, blocked): (Vec<Step>, Vec<Step>) = rest
            .into_iter()
            .partition(|s| s.depends_on.iter().all(|d| done.contains(d)));
        if ready.is_empty() {
            return Err(bad("the plan has a dependency cycle"));
        }
        for s in ready {
            done.insert(s.id.clone());
            out.push(s);
        }
        rest = blocked;
    }
    Ok(out)
}

/// Whether the owner's request is one that may directly trigger the given tool at all.
pub fn is_action(p: &Perception) -> Option<Impact> {
    match &p.intent {
        Intent::Action { impact, .. } => Some(*impact),
        _ => None,
    }
}

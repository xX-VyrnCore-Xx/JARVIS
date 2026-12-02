//! Plan execution through the core's single authorization gate, with bounded replanning. Every
//! attempt is decided by the deterministic policy using the action's provenance; a denial is final
//! for that action and is never "planned around" by asking the model again.

use crate::plan::{Plan, Step};
use jarvis_contracts::ErrorCode;
use jarvis_core::policy::Gate;
use std::collections::BTreeSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Done,
    /// The policy refused every candidate.
    Blocked(String),
    /// Allowed but failed or did not satisfy its verification predicate.
    Failed(String),
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StepTrace {
    pub id: String,
    pub status: Status,
    pub attempts: usize,
    pub output: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub steps: Vec<StepTrace>,
    pub replans: u32,
    /// Failures remained when the replanning bound was reached.
    pub exhausted: bool,
}

impl Report {
    pub fn failed(&self) -> bool {
        self.steps
            .iter()
            .any(|s| matches!(s.status, Status::Failed(_)))
    }
    pub fn status_of(&self, id: &str) -> Option<&Status> {
        self.steps
            .iter()
            .rev()
            .find(|s| s.id == id)
            .map(|s| &s.status)
    }
}

fn run_step(
    step: &Step,
    gate: &Gate,
    actor: &str,
    effects: &mut BTreeSet<(String, String)>,
) -> StepTrace {
    let mut attempts = 0;
    let mut last = Status::Failed("no candidate".into());
    let mut blocked = 0;
    for c in &step.candidates {
        let key = (c.action.tool.clone(), c.action.resource.clone());
        if effects.contains(&key) {
            return StepTrace {
                id: step.id.clone(),
                status: Status::Done,
                attempts,
                output: None,
            };
        }
        attempts += 1;
        match gate.run_from(actor, &c.action.tool, &c.action.resource, c.provenance) {
            Ok(out) => {
                effects.insert(key);
                if step.verify.holds(&out) {
                    return StepTrace {
                        id: step.id.clone(),
                        status: Status::Done,
                        attempts,
                        output: Some(out),
                    };
                }
                last = Status::Failed("verification predicate not satisfied".into());
            }
            Err(e) if e.code == ErrorCode::PermissionDenied => {
                blocked += 1;
                last = Status::Blocked(e.message);
            }
            Err(e) => last = Status::Failed(e.message),
        }
    }
    // Blocked only if the policy was the sole reason nothing ran.
    let status = if blocked == step.candidates.len() {
        last
    } else if matches!(last, Status::Blocked(_)) {
        Status::Failed("remaining candidates were refused".into())
    } else {
        last
    };
    StepTrace {
        id: step.id.clone(),
        status,
        attempts,
        output: None,
    }
}

fn run_once(
    plan: &Plan,
    gate: &Gate,
    actor: &str,
    effects: &mut BTreeSet<(String, String)>,
) -> Vec<StepTrace> {
    let mut traces: Vec<StepTrace> = vec![];
    for step in &plan.steps {
        let dep_ok = step.depends_on.iter().all(|d| {
            traces
                .iter()
                .any(|t| &t.id == d && t.status == Status::Done)
        });
        if !dep_ok {
            traces.push(StepTrace {
                id: step.id.clone(),
                status: Status::Skipped,
                attempts: 0,
                output: None,
            });
            continue;
        }
        traces.push(run_step(step, gate, actor, effects));
    }
    traces
}

/// Execute `plan`. When a step *fails* (not when it is blocked), `replan` may supply a new plan, at
/// most `max_replans` times. Actions that already ran are not run again.
pub fn execute(
    plan: &Plan,
    gate: &Gate,
    actor: &str,
    max_replans: u32,
    replan: &mut dyn FnMut(&Plan, &Report) -> Option<Plan>,
) -> Report {
    let mut effects = BTreeSet::new();
    let mut current = plan.clone();
    let mut report = Report::default();
    loop {
        report.steps = run_once(&current, gate, actor, &mut effects);
        if !report.failed() {
            return report;
        }
        if report.replans >= max_replans {
            report.exhausted = true;
            return report;
        }
        match replan(&current, &report) {
            Some(next) => {
                report.replans += 1;
                current = next;
            }
            None => return report,
        }
    }
}

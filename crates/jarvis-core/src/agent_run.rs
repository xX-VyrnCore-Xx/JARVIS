//! One agent run at a time, in the background, with a live view (ADR-037). The loop itself is in
//! `agent_loop`; this only starts it, lets the owner watch it and stop it.

use crate::agent_loop::{roles, Ending, Model, Report, Role, Step};
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// What runs once a background run has ended with a report.
pub(crate) type AfterRun = Box<dyn FnOnce(&Arc<Core>, &Report) + Send>;

pub(crate) struct Session {
    stop: Arc<AtomicBool>,
    view: Arc<Mutex<Value>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn step_json(s: &Step) -> Value {
    json!({"n": s.n, "by": s.by, "tool": s.tool, "target": s.target, "outcome": s.outcome,
        "withheld": s.withheld, "shown": s.shown})
}

impl Core {
    /// Start a run with the cloud model.
    pub fn agent_start(self: &Arc<Self>, role: &str, goal: &str) -> Result<Value, JarvisError> {
        let model = self.agent_model()?;
        self.agent_start_with(model, role, goal)
    }

    /// Start a run with the given model. Refused while another run is going.
    pub fn agent_start_with(
        self: &Arc<Self>,
        model: Arc<dyn Model>,
        role: &str,
        goal: &str,
    ) -> Result<Value, JarvisError> {
        let role = roles()
            .into_iter()
            .find(|r| r.name == role)
            .ok_or_else(|| JarvisError::new(ErrorCode::InvalidArgument, "unknown role"))?;
        self.agent_start_role(model, role, goal)
    }

    /// Start a run with an explicit role (a skill narrows a role, ADR-043). Refused while another run is going.
    pub(crate) fn agent_start_role(
        self: &Arc<Self>,
        model: Arc<dyn Model>,
        role: Role,
        goal: &str,
    ) -> Result<Value, JarvisError> {
        self.agent_start_role_then(model, role, goal, None)
    }

    /// Like [`Self::agent_start_role`], and when the run has ended with a report, calls `then` with it once
    /// (Dot turns the answer of a background pass into an inbox note this way).
    pub(crate) fn agent_start_role_then(
        self: &Arc<Self>,
        model: Arc<dyn Model>,
        role: Role,
        goal: &str,
        then: Option<AfterRun>,
    ) -> Result<Value, JarvisError> {
        self.admit()?;
        self.tools()?;
        if goal.trim().is_empty() || goal.len() > 4000 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "a goal is 1 to 4000 characters",
            ));
        }
        let mut slot = lock(&self.agent_run);
        if let Some(s) = slot.as_ref() {
            if lock(&s.view)["running"] == json!(true) {
                return Err(JarvisError::new(
                    ErrorCode::ResourceExhausted,
                    "an agent is already working: stop it or wait for it to finish",
                ));
            }
        }
        let stop = Arc::new(AtomicBool::new(false));
        let view = Arc::new(Mutex::new(json!({
            "running": true, "role": role.name, "goal": goal, "steps": [],
            "ending": null, "reason": null, "answer": null,
        })));
        *slot = Some(Session {
            stop: stop.clone(),
            view: view.clone(),
        });
        drop(slot);
        let core = self.clone();
        let goal = goal.to_string();
        std::thread::spawn(move || {
            let live = view.clone();
            let on_step = move |s: &Step| {
                if let Some(a) = lock(&live)["steps"].as_array_mut() {
                    a.push(step_json(s));
                }
            };
            let report = core.agent_run_with(
                model.as_ref(),
                &role,
                &goal,
                &stop,
                &|p| core.cloud_ok(p),
                &on_step,
            );
            if let (Ok(r), Some(f)) = (&report, then) {
                f(&core, r);
            }
            let mut v = lock(&view);
            v["running"] = json!(false);
            match report {
                Ok(r) => {
                    v["ending"] = json!(match r.ending {
                        Ending::Done => "done",
                        Ending::Stopped => "stopped",
                        Ending::Failed => "failed",
                    });
                    v["reason"] = json!(r.reason);
                    v["answer"] = json!(r.answer);
                }
                Err(e) => {
                    v["ending"] = json!("failed");
                    v["reason"] = json!(e.message);
                }
            }
        });
        Ok(json!({"started": true}))
    }

    /// Ask the running agent to stop at its next step (a request waiting for approval is cancelled).
    pub fn agent_stop(&self) -> Value {
        match lock(&self.agent_run).as_ref() {
            Some(s) => {
                s.stop.store(true, Ordering::SeqCst);
                json!({"stopping": true})
            }
            None => json!({"stopping": false}),
        }
    }

    /// What the owner sees: the roles, and the current or last run with every step so far.
    pub fn agent_status(&self) -> Value {
        let run = lock(&self.agent_run)
            .as_ref()
            .map(|s| lock(&s.view).clone());
        let roles: Vec<Value> = roles()
            .iter()
            .map(|r| json!({"name": r.name, "tools": r.tools}))
            .collect();
        json!({"roles": roles, "run": run, "cloud": self.agent_model().is_ok()})
    }
}

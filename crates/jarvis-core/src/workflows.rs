//! The workflow engine behind the daemon (M10, "connect the engines"). A workflow is a durable
//! graph of steps, and each step is one call of a read-only tool from the tool registry, so every
//! step goes through the same folders, grants and audit trail as a direct call. Definitions are
//! stored with the run, so a run left unfinished by a restart is found again and finished. Safe
//! mode cancels runs and refuses new ones. Steps with side effects do not exist yet: no effector
//! or reconciliation is involved.

use crate::recovery::Notice;
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_workflow::{Engine, RunState, Spec, StepRunner, StepSpec};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

const MAX_STEPS: usize = 20;
const MAX_ACTIVE: i64 = 4;
const DEFAULT_DEADLINE_MS: i64 = 300_000;
const MAX_RESULT: usize = 64 * 1024;

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

struct ToolSteps {
    core: Arc<Core>,
    defs: HashMap<String, (String, Value)>,
}

impl StepRunner for ToolSteps {
    fn run(&self, step: &str, _deps: &BTreeMap<String, String>) -> Result<String, String> {
        let (tool, args) = self
            .defs
            .get(step)
            .ok_or("the step has no stored definition")?;
        let out = self.core.tool_run(tool, args).map_err(|e| e.message)?;
        let text = out["data"].to_string();
        if text.len() > MAX_RESULT {
            return Err("result too large for a workflow step".into());
        }
        Ok(text)
    }
}

impl Core {
    /// Validate and store a run without starting it. Used by `workflow_start` and by tests that
    /// need a run left behind by a restart.
    pub fn workflow_store_only(&self, steps: &[Value]) -> Result<String, JarvisError> {
        self.workflow_create(steps, DEFAULT_DEADLINE_MS)
    }

    fn workflow_create(&self, steps: &[Value], deadline_ms: i64) -> Result<String, JarvisError> {
        self.admit()?;
        if steps.is_empty() || steps.len() > MAX_STEPS {
            return Err(invalid("a workflow has 1 to 20 steps"));
        }
        let mut specs = Vec::new();
        let mut defs = Vec::new();
        for s in steps {
            let name = s
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("every step needs a name"))?;
            let tool = s
                .get("tool")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("every step needs a tool"))?;
            if !self.tool_is_implemented(tool)? {
                return Err(invalid("a step names a tool that cannot run"));
            }
            let args = s.get("args").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Err(invalid("step arguments must be an object"));
            }
            let deps: Vec<String> = match s.get("deps") {
                None => vec![],
                Some(d) => d
                    .as_array()
                    .ok_or_else(|| invalid("deps must be a list of step names"))?
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .map(str::to_string)
                            .ok_or_else(|| invalid("deps must be a list of step names"))
                    })
                    .collect::<Result<_, _>>()?,
            };
            let attempts = s
                .get("max_attempts")
                .map_or(Some(1), Value::as_u64)
                .filter(|n| (1..=3).contains(n));
            let attempts =
                u32::try_from(attempts.ok_or_else(|| invalid("max_attempts is 1 to 3"))?)
                    .unwrap_or(1);
            specs.push(StepSpec {
                name: name.into(),
                deps,
                priority: 0,
                max_attempts: attempts,
                when: None,
            });
            defs.push((name.to_string(), tool.to_string(), args.to_string()));
        }
        let active: i64 = self.store.read(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM wf_runs WHERE state IN ('QUEUED','RUNNING')",
                [],
                |r| r.get(0),
            )
        })?;
        if active >= MAX_ACTIVE {
            return Err(JarvisError::new(
                ErrorCode::ResourceExhausted,
                "too many workflows are running",
            ));
        }
        let now = jarvis_contracts::now_unix_ms();
        let engine = Engine::new(&self.store);
        let id = engine.create(
            &Spec {
                priority: 0,
                deadline_ms: now + deadline_ms,
                steps: specs,
            },
            now,
        )?;
        let stored = self.store.write(|tx| {
            for (name, tool, args) in &defs {
                tx.execute(
                    "INSERT INTO wf_defs(run_id, name, tool, args) VALUES (?1, ?2, ?3, ?4)",
                    jarvis_store::rusqlite::params![id, name, tool, args],
                )?;
            }
            Ok(())
        });
        if let Err(e) = stored {
            if let Ok((_, rev)) = engine.run(&id) {
                let _ = engine.cancel(&id, rev);
            }
            return Err(e);
        }
        Ok(id)
    }

    /// Store a run and start it in the background.
    pub fn workflow_start(
        self: &Arc<Self>,
        steps: &[Value],
        deadline_ms: Option<i64>,
    ) -> Result<String, JarvisError> {
        let deadline = deadline_ms.unwrap_or(DEFAULT_DEADLINE_MS);
        if !(1_000..=3_600_000).contains(&deadline) {
            return Err(invalid("the deadline is 1 second to 1 hour"));
        }
        let id = self.workflow_create(steps, deadline)?;
        self.spawn_workflow(id.clone());
        Ok(id)
    }

    fn definitions(&self, id: &str) -> Result<HashMap<String, (String, Value)>, JarvisError> {
        let rows: Vec<(String, String, String)> = self.store.read(|c| {
            let mut st = c.prepare("SELECT name, tool, args FROM wf_defs WHERE run_id = ?1")?;
            let it = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            it.collect::<Result<Vec<_>, _>>()
        })?;
        Ok(rows
            .into_iter()
            .map(|(n, t, a)| {
                (
                    n,
                    (t, serde_json::from_str(&a).unwrap_or_else(|_| json!({}))),
                )
            })
            .collect())
    }

    fn spawn_workflow(self: &Arc<Self>, id: String) {
        let core = Arc::clone(self);
        std::thread::spawn(move || {
            let Ok(defs) = core.definitions(&id) else {
                return;
            };
            let runner = ToolSteps {
                core: Arc::clone(&core),
                defs,
            };
            loop {
                let engine = Engine::new(&core.store);
                // Safe mode or shutdown: stop the run instead of letting it go on.
                if core.admit().is_err() || core.cancel.is_cancelled() {
                    if let Ok((s, rev)) = engine.run(&id) {
                        if !s.is_terminal() {
                            let _ = engine.cancel(&id, rev);
                            let _ = engine.tick(&id, &runner, jarvis_contracts::now_unix_ms(), 1);
                        }
                    }
                    return;
                }
                match engine.tick(&id, &runner, jarvis_contracts::now_unix_ms(), 2) {
                    Ok(s)
                        if s.is_terminal()
                            || matches!(s, RunState::Paused | RunState::Reconciling) =>
                    {
                        core.notify_workflow(s);
                        return;
                    }
                    Ok(_) => std::thread::sleep(Duration::from_millis(500)),
                    Err(_) => return,
                }
            }
        });
    }

    /// Tell the owner a run ended or is waiting for them. The words are fixed: nothing a step
    /// returned (which is data from outside) ever reaches a notification.
    fn notify_workflow(&self, state: RunState) {
        let text = match state {
            RunState::Succeeded => "A workflow finished",
            RunState::Failed => "A workflow failed",
            RunState::Cancelled => "A workflow was cancelled",
            RunState::Paused => "A workflow is paused and waits for you",
            RunState::Reconciling => "A workflow needs your decision",
            RunState::Queued | RunState::Running => return,
        };
        let _ = self.notifier.notice(&Notice {
            kind: "workflow".into(),
            text: text.into(),
        });
    }

    /// After a restart: runs that were unfinished go back to the queue and are run again from their
    /// last committed step. Nothing happens while tools are off. Returns how many were resumed.
    pub fn resume_workflows(self: &Arc<Self>) -> Result<usize, JarvisError> {
        if self.tools().is_err() {
            return Ok(0);
        }
        Engine::new(&self.store).recover()?;
        let ids: Vec<String> = self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT id FROM wf_runs WHERE state IN ('QUEUED','RUNNING') AND id IN (SELECT run_id FROM wf_defs) ORDER BY created_at",
            )?;
            let it = st.query_map([], |r| r.get::<_, String>(0))?;
            it.collect::<Result<Vec<_>, _>>()
        })?;
        for id in &ids {
            self.spawn_workflow(id.clone());
        }
        Ok(ids.len())
    }

    /// The newest runs with their steps. A step's result is data returned by a tool.
    pub fn workflows_view(&self) -> Result<Value, JarvisError> {
        let enabled = self.tools().is_ok();
        let runs: Vec<(String, String, i64, i64)> = self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT id, state, revision, created_at FROM wf_runs WHERE id IN (SELECT run_id FROM wf_defs) ORDER BY created_at DESC, rowid DESC LIMIT 20",
            )?;
            let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            it.collect::<Result<Vec<_>, _>>()
        })?;
        let mut out = Vec::new();
        for (id, state, revision, created_at) in runs {
            let steps: Vec<Value> = self.store.read(|c| {
                let mut st = c.prepare(
                    "SELECT d.name, d.tool, s.state, s.attempts, s.result FROM wf_defs d
                     JOIN wf_steps s ON s.run_id = d.run_id AND s.name = d.name WHERE d.run_id = ?1 ORDER BY d.rowid",
                )?;
                let it = st.query_map([&id], |r| {
                    let result: Option<String> = r.get(4)?;
                    Ok(json!({"name": r.get::<_, String>(0)?, "tool": r.get::<_, String>(1)?, "state": r.get::<_, String>(2)?,
                        "attempts": r.get::<_, i64>(3)?, "result": result.map(|t| t.chars().take(2000).collect::<String>())}))
                })?;
                it.collect::<Result<Vec<_>, _>>()
            })?;
            out.push(json!({"id": id, "state": state, "revision": revision, "created_at": created_at, "steps": steps}));
        }
        Ok(json!({"enabled": enabled, "runs": out}))
    }
}

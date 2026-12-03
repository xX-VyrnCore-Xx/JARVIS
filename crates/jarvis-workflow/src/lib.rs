//! Persistent DAG scheduler (M5 slice S2, REQ-WORKFLOW-001/003). A run is a set of steps with
//! dependency edges; every state change is one transaction, so a crash leaves the last committed
//! step result (the checkpoint) and nothing half-written. Run changes use compare-and-swap on a
//! revision. Effects, idempotency keys and reconciliation are slice S3.

use jarvis_contracts::{new_uuid, ErrorCode, JarvisError};
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension, Transaction};
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod effects;
pub use effects::{EffectSpec, Effector, Outcome, Reconciliation};

pub const MAX_STEPS: usize = 200;
const MAX_PARALLEL: usize = 16;
const BACKOFF_BASE_MS: i64 = 30_000;
const BACKOFF_CAP_MS: i64 = 300_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepSpec {
    pub name: String,
    pub deps: Vec<String>,
    pub priority: i64,
    pub max_attempts: u32,
    /// Run only when this dependency finished with exactly this result; otherwise the step is skipped.
    pub when: Option<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    pub priority: i64,
    pub deadline_ms: i64,
    pub steps: Vec<StepSpec>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunState {
    Queued,
    Running,
    Paused,
    Reconciling,
    Cancelled,
    Succeeded,
    Failed,
}

impl RunState {
    const fn db(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Running => "RUNNING",
            Self::Paused => "PAUSED",
            Self::Reconciling => "RECONCILING",
            Self::Cancelled => "CANCELLED",
            Self::Succeeded => "SUCCEEDED",
            Self::Failed => "FAILED",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "RUNNING" => Self::Running,
            "PAUSED" => Self::Paused,
            "RECONCILING" => Self::Reconciling,
            "CANCELLED" => Self::Cancelled,
            "SUCCEEDED" => Self::Succeeded,
            "FAILED" => Self::Failed,
            _ => Self::Queued,
        }
    }
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Cancelled | Self::Succeeded | Self::Failed)
    }
}

/// What the scheduler calls for each ready step. It gets the results of the step's dependencies.
pub trait StepRunner: Sync {
    fn run(&self, step: &str, deps: &BTreeMap<String, String>) -> Result<String, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepInfo {
    pub state: String,
    pub attempts: u32,
    pub result: Option<String>,
}

pub struct Engine<'a> {
    pub(crate) store: &'a Store,
}

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn validate(spec: &Spec) -> Result<(), JarvisError> {
    if spec.steps.is_empty() || spec.steps.len() > MAX_STEPS {
        return Err(invalid("a workflow has 1 to 200 steps"));
    }
    let mut names = BTreeSet::new();
    for s in &spec.steps {
        let ok =
            !s.name.is_empty() && s.name.len() <= 64 && s.name.chars().all(|c| !c.is_control());
        if !ok || !names.insert(s.name.as_str()) {
            return Err(invalid("step names must be unique, non-empty and short"));
        }
        if s.max_attempts == 0 || s.max_attempts > 10 {
            return Err(invalid("max_attempts is 1 to 10"));
        }
    }
    for s in &spec.steps {
        if s.deps
            .iter()
            .any(|d| !names.contains(d.as_str()) || *d == s.name)
        {
            return Err(invalid("a dependency must be another step of the workflow"));
        }
        if let Some((dep, _)) = &s.when {
            if !s.deps.contains(dep) {
                return Err(invalid("a condition must refer to a dependency"));
            }
        }
    }
    // Kahn's algorithm: anything left over is on a cycle.
    let mut left: HashMap<&str, usize> = spec
        .steps
        .iter()
        .map(|s| {
            (
                s.name.as_str(),
                s.deps.iter().collect::<BTreeSet<_>>().len(),
            )
        })
        .collect();
    let mut done = 0;
    let mut queue: Vec<&str> = left
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(k, _)| *k)
        .collect();
    while let Some(n) = queue.pop() {
        done += 1;
        for s in &spec.steps {
            if s.deps.iter().any(|d| d == n)
                && s.deps
                    .iter()
                    .collect::<BTreeSet<_>>()
                    .contains(&n.to_string())
            {
                let c = left.get_mut(s.name.as_str()).expect("known step");
                *c -= 1;
                if *c == 0 {
                    queue.push(s.name.as_str());
                }
            }
        }
    }
    if done != spec.steps.len() {
        return Err(invalid("the workflow has a cycle"));
    }
    Ok(())
}

struct Row {
    state: String,
    priority: i64,
    next: i64,
    when: Option<(String, String)>,
    result: Option<String>,
}

enum Plan {
    Done(RunState),
    Deadline,
    Batch(Vec<(String, BTreeMap<String, String>)>),
}

fn bump(tx: &Transaction<'_>, id: &str, to: RunState) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE wf_runs SET state = ?2, revision = revision + 1 WHERE id = ?1",
        params![id, to.db()],
    )?;
    Ok(())
}

impl<'a> Engine<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    pub fn create(&self, spec: &Spec, now_ms: i64) -> Result<String, JarvisError> {
        validate(spec)?;
        let id = new_uuid();
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO wf_runs(id, state, revision, priority, deadline_ms, created_at) VALUES (?1,'QUEUED',1,?2,?3,?4)",
                params![id, spec.priority, spec.deadline_ms, now_ms],
            )?;
            for s in &spec.steps {
                let (wd, wr) = s.when.clone().unzip();
                tx.execute(
                    "INSERT INTO wf_steps(run_id, name, state, priority, max_attempts, when_dep, when_result) VALUES (?1,?2,'PENDING',?3,?4,?5,?6)",
                    params![id, s.name, s.priority, s.max_attempts, wd, wr],
                )?;
                for d in s.deps.iter().collect::<BTreeSet<_>>() {
                    tx.execute("INSERT INTO wf_edges(run_id, step, depends_on) VALUES (?1,?2,?3)", params![id, s.name, d])?;
                }
            }
            Ok(())
        })?;
        Ok(id)
    }

    /// The run's state and its revision.
    pub fn run(&self, id: &str) -> Result<(RunState, i64), JarvisError> {
        self.store.read(|c| {
            c.query_row(
                "SELECT state, revision FROM wf_runs WHERE id = ?1",
                params![id],
                |r| Ok((RunState::parse(&r.get::<_, String>(0)?), r.get(1)?)),
            )
        })
    }

    pub fn step(&self, id: &str, name: &str) -> Result<StepInfo, JarvisError> {
        self.store.read(|c| {
            c.query_row(
                "SELECT state, attempts, result FROM wf_steps WHERE run_id = ?1 AND name = ?2",
                params![id, name],
                |r| {
                    Ok(StepInfo {
                        state: r.get(0)?,
                        attempts: r.get(1)?,
                        result: r.get(2)?,
                    })
                },
            )
        })
    }

    /// Change a run's state only if its revision is still `rev`; the loser of a race gets an error.
    fn transition(
        &self,
        id: &str,
        rev: i64,
        from: &[RunState],
        to: RunState,
        cancel_flag: bool,
    ) -> Result<i64, JarvisError> {
        self.store
            .write(|tx| {
                let cur: Option<(String, i64)> = tx
                    .query_row("SELECT state, revision FROM wf_runs WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?)))
                    .ok();
                let Some((state, revision)) = cur else { return Ok(Err("unknown run")) };
                if revision != rev {
                    return Ok(Err("the run changed; read it again"));
                }
                if !from.iter().any(|f| f.db() == state) {
                    return Ok(Err("not allowed in this state"));
                }
                if cancel_flag && state == "RUNNING" {
                    tx.execute("UPDATE wf_runs SET cancel_requested = 1, revision = revision + 1 WHERE id = ?1", params![id])?;
                } else {
                    bump(tx, id, to)?;
                }
                Ok(Ok(revision + 1))
            })?
            .map_err(invalid)
    }

    pub fn pause(&self, id: &str, rev: i64) -> Result<i64, JarvisError> {
        self.transition(
            id,
            rev,
            &[RunState::Queued, RunState::Running],
            RunState::Paused,
            false,
        )
    }

    pub fn resume(&self, id: &str, rev: i64) -> Result<i64, JarvisError> {
        self.transition(id, rev, &[RunState::Paused], RunState::Queued, false)
    }

    /// Cooperative: a running step finishes, nothing after it starts. It never undoes a step.
    pub fn cancel(&self, id: &str, rev: i64) -> Result<i64, JarvisError> {
        self.transition(
            id,
            rev,
            &[RunState::Queued, RunState::Running, RunState::Paused],
            RunState::Cancelled,
            true,
        )
    }

    /// After a restart: steps that were running when the process died go back to pending, and
    /// running runs go back to the queue. Finished steps are never touched.
    pub fn recover(&self) -> Result<usize, JarvisError> {
        self.store.write(|tx| {
            // An unsafe effect whose intent was recorded may or may not have happened: never re-run it.
            let doubtful: Vec<(String, String, String)> = {
                let mut q = tx.prepare(
                    "SELECT s.run_id, s.name, e.key FROM wf_steps s JOIN wf_effects e ON e.run_id = s.run_id AND e.step = s.name
                     WHERE s.state = 'RUNNING' AND e.safe = 0 AND e.status IN ('INTENT','UNKNOWN')
                       AND s.run_id IN (SELECT id FROM wf_runs WHERE state IN ('QUEUED','RUNNING','PAUSED'))",
                )?;
                let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
                rows
            };
            for (run, step, key) in doubtful {
                effects::open(tx, &run, &step, &key, "interrupted while an effect was in flight", 0)?;
                tx.execute("UPDATE wf_steps SET state = 'RECONCILING' WHERE run_id = ?1 AND name = ?2", params![run, step])?;
                tx.execute(
                    "UPDATE wf_runs SET state = 'RECONCILING', revision = revision + 1 WHERE id = ?1 AND state IN ('QUEUED','RUNNING','PAUSED')",
                    params![run],
                )?;
            }
            let n = tx.execute(
                "UPDATE wf_steps SET state = 'PENDING' WHERE state = 'RUNNING' AND run_id IN (SELECT id FROM wf_runs WHERE state IN ('QUEUED','RUNNING','PAUSED'))",
                [],
            )?;
            tx.execute("UPDATE wf_runs SET state = 'QUEUED', revision = revision + 1 WHERE state = 'RUNNING'", [])?;
            Ok(n)
        })
    }

    fn plan(&self, id: &str, now: i64, max_parallel: usize) -> Result<Plan, JarvisError> {
        self.store.write(|tx| {
            let (state, deadline, cancel): (String, i64, i64) = tx.query_row(
                "SELECT state, deadline_ms, cancel_requested FROM wf_runs WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let st = RunState::parse(&state);
            if st.is_terminal() || matches!(st, RunState::Paused | RunState::Reconciling) {
                return Ok(Plan::Done(st));
            }
            if cancel == 1 {
                bump(tx, id, RunState::Cancelled)?;
                return Ok(Plan::Done(RunState::Cancelled));
            }
            if now > deadline {
                bump(tx, id, RunState::Failed)?;
                return Ok(Plan::Deadline);
            }
            let mut rows: BTreeMap<String, Row> = BTreeMap::new();
            let mut q = tx.prepare("SELECT name, state, priority, next_eligible_ms, when_dep, when_result, result FROM wf_steps WHERE run_id = ?1")?;
            for r in q.query_map(params![id], |r| {
                let wd: Option<String> = r.get(4)?;
                let wr: Option<String> = r.get(5)?;
                Ok((r.get::<_, String>(0)?, Row { state: r.get(1)?, priority: r.get(2)?, next: r.get(3)?, when: wd.zip(wr), result: r.get(6)? }))
            })? {
                let (n, row) = r?;
                rows.insert(n, row);
            }
            let mut deps: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let mut q = tx.prepare("SELECT step, depends_on FROM wf_edges WHERE run_id = ?1")?;
            for r in q.query_map(params![id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
                let (s, d) = r?;
                deps.entry(s).or_default().push(d);
            }
            // Skip what can no longer run: a condition that failed, or a skipped dependency.
            loop {
                let mut skip = Vec::new();
                for (n, r) in &rows {
                    if r.state != "PENDING" {
                        continue;
                    }
                    let d = deps.get(n).map_or(&[][..], Vec::as_slice);
                    let dep_skipped = d.iter().any(|x| rows[x].state == "SKIPPED");
                    let cond_fails = r.when.as_ref().is_some_and(|(dep, want)| {
                        rows[dep].state == "SUCCEEDED" && rows[dep].result.as_deref() != Some(want.as_str())
                    });
                    if dep_skipped || cond_fails {
                        skip.push(n.clone());
                    }
                }
                if skip.is_empty() {
                    break;
                }
                for n in skip {
                    tx.execute("UPDATE wf_steps SET state = 'SKIPPED' WHERE run_id = ?1 AND name = ?2", params![id, n])?;
                    rows.get_mut(&n).expect("known").state = "SKIPPED".into();
                }
            }
            let mut ready: Vec<&String> = rows
                .iter()
                .filter(|(n, r)| {
                    r.state == "PENDING"
                        && r.next <= now
                        && deps.get(*n).map_or(&[][..], Vec::as_slice).iter().all(|d| rows[d].state == "SUCCEEDED")
                })
                .map(|(n, _)| n)
                .collect();
            ready.sort_by(|a, b| rows[*b].priority.cmp(&rows[*a].priority).then(a.cmp(b)));
            ready.truncate(max_parallel);
            if ready.is_empty() {
                let any = |s: &str| rows.values().any(|r| r.state == s);
                let next = if any("FAILED") {
                    RunState::Failed
                } else if rows.values().all(|r| r.state == "SUCCEEDED" || r.state == "SKIPPED") {
                    RunState::Succeeded
                } else if any("RUNNING") {
                    RunState::Running
                } else {
                    RunState::Queued
                };
                if next != st {
                    bump(tx, id, next)?;
                }
                return Ok(Plan::Done(next));
            }
            let mut batch = Vec::new();
            for n in ready {
                tx.execute("UPDATE wf_steps SET state = 'RUNNING' WHERE run_id = ?1 AND name = ?2 AND state = 'PENDING'", params![id, n])?;
                let results: BTreeMap<String, String> = deps
                    .get(n)
                    .into_iter()
                    .flatten()
                    .map(|d| (d.clone(), rows[d].result.clone().unwrap_or_default()))
                    .collect();
                batch.push((n.clone(), results));
            }
            if st != RunState::Running {
                bump(tx, id, RunState::Running)?;
            }
            Ok(Plan::Batch(batch))
        })
    }

    fn commit(
        &self,
        id: &str,
        step: &str,
        out: Result<String, String>,
        now: i64,
    ) -> Result<(), JarvisError> {
        self.store.write(|tx| {
            match out {
                Ok(result) => {
                    tx.execute(
                        "UPDATE wf_steps SET state = 'SUCCEEDED', result = ?3 WHERE run_id = ?1 AND name = ?2 AND state = 'RUNNING'",
                        params![id, step, result],
                    )?;
                }
                Err(_) => {
                    let open: i64 = tx
                        .query_row(
                            "SELECT COUNT(*) FROM wf_reconciliations WHERE run_id = ?1 AND step = ?2 AND state = 'OPEN'",
                            params![id, step],
                            |r| r.get(0),
                        )
                        .optional()?
                        .unwrap_or(0);
                    if open > 0 {
                        tx.execute("UPDATE wf_steps SET state = 'RECONCILING' WHERE run_id = ?1 AND name = ?2", params![id, step])?;
                        tx.execute(
                            "UPDATE wf_runs SET state = 'RECONCILING', revision = revision + 1 WHERE id = ?1 AND state IN ('QUEUED','RUNNING','PAUSED')",
                            params![id],
                        )?;
                        return Ok(());
                    }
                    let (attempts, max): (i64, i64) = tx.query_row(
                        "SELECT attempts, max_attempts FROM wf_steps WHERE run_id = ?1 AND name = ?2",
                        params![id, step],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?;
                    let attempts = attempts + 1;
                    if attempts >= max {
                        tx.execute("UPDATE wf_steps SET state = 'FAILED', attempts = ?3 WHERE run_id = ?1 AND name = ?2", params![id, step, attempts])?;
                        tx.execute(
                            "UPDATE wf_runs SET state = 'FAILED', revision = revision + 1 WHERE id = ?1 AND state IN ('QUEUED','RUNNING','PAUSED')",
                            params![id],
                        )?;
                    } else {
                        let wait = (BACKOFF_BASE_MS << (attempts - 1)).min(BACKOFF_CAP_MS);
                        tx.execute(
                            "UPDATE wf_steps SET state = 'PENDING', attempts = ?3, next_eligible_ms = ?4 WHERE run_id = ?1 AND name = ?2",
                            params![id, step, attempts, now + wait],
                        )?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Run ready steps (up to `max_parallel` at once) until the run stops: finished, failed,
    /// paused, cancelled, or waiting for a retry time. Each step result is committed as it ends.
    pub fn tick(
        &self,
        id: &str,
        runner: &dyn StepRunner,
        now_ms: i64,
        max_parallel: usize,
    ) -> Result<RunState, JarvisError> {
        let width = max_parallel.clamp(1, MAX_PARALLEL);
        loop {
            match self.plan(id, now_ms, width)? {
                Plan::Done(s) => return Ok(s),
                Plan::Deadline => {
                    return Err(JarvisError::new(
                        ErrorCode::DeadlineExceeded,
                        "the workflow deadline passed",
                    ))
                }
                Plan::Batch(batch) => {
                    let errors: Vec<Option<JarvisError>> = std::thread::scope(|sc| {
                        let handles: Vec<_> = batch
                            .iter()
                            .map(|(name, deps)| {
                                sc.spawn(move || {
                                    let out = runner.run(name, deps);
                                    self.commit(id, name, out, now_ms).err()
                                })
                            })
                            .collect();
                        handles
                            .into_iter()
                            .map(|h| h.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
                            .collect()
                    });
                    if let Some(e) = errors.into_iter().flatten().next() {
                        return Err(e);
                    }
                }
            }
        }
    }
}

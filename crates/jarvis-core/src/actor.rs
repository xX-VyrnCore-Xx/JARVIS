//! Worker supervisor (REQ-SYSTEM-CORE-001/003, REQ-ARCHITECTURE-001/002).
//!
//! One actor owns the worker child process, the bounded dispatch queue and in-flight bookkeeping.
//! A worker only *proposes*: it reports results and tool proposals over a line protocol; the core
//! records state, applies effects exactly once and decides every privileged action via [`Gate`].

use crate::lifecycle::{Lifecycle, State};
use crate::policy::Gate;
use crate::recovery::{
    checkpoint, open_incident, open_reconciliation, resume_suspended, sha_hex, suspend_pending,
    Notifier,
};
use crate::CoreConfig;
use jarvis_host::{cpu_seconds, limits, rss_kib, Governor, Level, Probe, Signals, Throttle};
use jarvis_privacy::log::RedactingLog;
use jarvis_security::sandbox::Spec;
use jarvis_store::{events::publish_in, Store};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Interactive work (a person waiting) is always served before background work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    Interactive,
    Background,
}

impl Priority {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "INTERACTIVE",
            Self::Background => "BACKGROUND",
        }
    }

    pub fn parse(s: &str) -> Self {
        if s == "BACKGROUND" {
            Self::Background
        } else {
            Self::Interactive
        }
    }
}

#[derive(Debug, Clone)]
pub struct Task {
    pub id: String,
    pub payload: String,
    pub priority: Priority,
    /// Absolute deadline (Unix ms). A task still running or queued after it is cancelled and marked
    /// DEADLINE_EXCEEDED.
    pub deadline_ms: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Health {
    pub worker_pid: Option<u32>,
    pub restarts: u32,
    pub inflight: usize,
    pub background_inflight: usize,
    pub quarantined: bool,
    pub duplicate_done: u64,
    pub protocol_violations: u64,
    /// Number of `JARVIS_*` environment variables visible to the worker (must be 0).
    pub worker_env_leaks: Option<usize>,
    pub last_restart_delay_ms: Option<u64>,
    /// Current throttling level decided by the host governor.
    pub level: Level,
    /// Number of times the level changed (observability for flapping).
    pub level_changes: u32,
    /// Most recent host signals sampled by the governor.
    pub signals: Option<Signals>,
}

#[derive(Default)]
pub struct Shared {
    pub lifecycle: Lifecycle,
    pub health: Mutex<Health>,
}

impl Shared {
    pub fn health(&self) -> Health {
        self.health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn update(&self, f: impl FnOnce(&mut Health)) {
        f(&mut self
            .health
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner));
    }
}

enum End {
    Cancelled,
    Died(Duration),
    /// The worker misbehaved in a way that warrants isolation and the owner's attention.
    Incident(&'static str, String),
}

enum Flow {
    Continue,
    Stop,
    Incident(&'static str, String),
}

/// Protocol violations tolerated in one worker session before it is isolated.
const MAX_VIOLATIONS: u64 = 3;

pub(crate) struct Actor {
    pub cfg: Arc<CoreConfig>,
    pub shared: Arc<Shared>,
    pub store: Arc<Store>,
    pub gate: Gate,
    pub notifier: Arc<dyn Notifier>,
    pub resume: Arc<Notify>,
    /// Tasks found safe to run by startup reconciliation, oldest first.
    pub recovered: Vec<Task>,
    pub log: Arc<RedactingLog>,
    pub probe: Arc<dyn Probe>,
    pub throttle: Throttle,
    /// Screens text that is about to be stored or shown to the owner.
    pub screen: jarvis_privacy::Classifier,
}

fn backoff(cfg: &CoreConfig, failures: u32) -> Duration {
    let shift = failures.saturating_sub(1).min(20);
    Duration::from_millis(
        cfg.backoff_base_ms
            .saturating_mul(1u64 << shift)
            .min(cfg.backoff_cap_ms),
    )
}

impl Actor {
    pub async fn run(
        self,
        mut rx: mpsc::Receiver<Task>,
        mut rx_bg: mpsc::Receiver<Task>,
        cancel: CancellationToken,
    ) {
        let mut redo: VecDeque<Task> = self.recovered.iter().cloned().collect();
        let mut failures = 0u32;
        let mut governor = Governor::new(self.throttle.clone());
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let end = match self.spawn() {
                Ok(child) => {
                    self.session(
                        child,
                        &mut rx,
                        &mut rx_bg,
                        &mut redo,
                        &mut governor,
                        &cancel,
                    )
                    .await
                }
                Err(()) => End::Died(Duration::ZERO),
            };
            let ran = match end {
                End::Cancelled => break,
                End::Died(ran) => ran,
                End::Incident(kind, detail) => {
                    self.shared.update(|h| {
                        h.worker_pid = None;
                        h.inflight = 0;
                    });
                    if !self
                        .safe_mode(kind, &detail, &mut rx, &mut rx_bg, &mut redo, &cancel)
                        .await
                    {
                        break;
                    }
                    failures = 0;
                    continue;
                }
            };
            self.shared.update(|h| {
                h.worker_pid = None;
                h.inflight = 0;
                h.restarts += 1;
            });
            let _ = self.shared.lifecycle.set(State::Degraded);
            if ran >= Duration::from_millis(self.cfg.stable_after_ms) {
                failures = 0;
            }
            failures += 1;
            if failures > self.cfg.max_consecutive_failures {
                let detail = format!("{failures} consecutive worker failures");
                if !self
                    .safe_mode(
                        "worker.crash_loop",
                        &detail,
                        &mut rx,
                        &mut rx_bg,
                        &mut redo,
                        &cancel,
                    )
                    .await
                {
                    break;
                }
                failures = 0;
                continue;
            }
            let delay = backoff(&self.cfg, failures);
            self.shared.update(|h| {
                h.last_restart_delay_ms = Some(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX))
            });
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                () = cancel.cancelled() => break,
            }
        }
    }

    /// Incident response: isolate (worker already stopped), suspend pending work, record the incident
    /// with a redacted detail, notify the owner and stay in safe mode until `resume`.
    /// Returns false when the core is shutting down instead.
    async fn safe_mode(
        &self,
        kind: &str,
        detail: &str,
        rx: &mut mpsc::Receiver<Task>,
        rx_bg: &mut mpsc::Receiver<Task>,
        redo: &mut VecDeque<Task>,
        cancel: &CancellationToken,
    ) -> bool {
        self.shared.update(|h| h.quarantined = true);
        let _ = self.shared.lifecycle.set(State::Degraded);
        while rx.try_recv().is_ok() {}
        while rx_bg.try_recv().is_ok() {}
        redo.clear();
        let _ = suspend_pending(&self.store);
        let _ = open_incident(&self.store, self.notifier.as_ref(), kind, detail);
        self.log.log("error", &format!("incident {kind}: {detail}"));
        tokio::select! {
            () = cancel.cancelled() => false,
            () = self.resume.notified() => {
                if let Ok(tasks) = resume_suspended(&self.store) {
                    redo.extend(tasks);
                }
                self.shared.update(|h| h.quarantined = false);
                true
            }
        }
    }

    fn spawn(&self) -> Result<Child, ()> {
        let mut cmd = if let Some(ws) = &self.cfg.worker_sandbox {
            // The worker process itself runs under the OS sandbox: deny-by-default, no network, only its
            // scratch directory writable. If the sandbox is not usable nothing is started (fail closed).
            let spec = Spec {
                exe: self.cfg.worker_path.clone(),
                args: self.cfg.worker_args.clone(),
                scratch: ws.scratch.clone(),
                read_only: ws.read_only.clone(),
                extra_exec: ws.extra_exec.clone(),
                timeout: Duration::from_secs(0),
            };
            let (program, argv) = ws.sandbox.wrap(&spec).map_err(|e| {
                self.log
                    .log("error", &format!("worker not started: {}", e.message))
            })?;
            let mut c = Command::new(program);
            c.args(argv).current_dir(&ws.scratch);
            c
        } else {
            let mut c = Command::new(&self.cfg.worker_path);
            c.args(&self.cfg.worker_args);
            c
        };
        // Clean environment: the worker gets no tokens, paths or credentials from the core.
        cmd.env_clear()
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd.spawn().map_err(|e| {
            self.log
                .log("error", &format!("worker spawn failed: {:?}", e.kind()))
        })
    }

    fn publish_inflight(&self, inflight: &[Task]) {
        let bg = inflight
            .iter()
            .filter(|t| t.priority == Priority::Background)
            .count();
        self.shared.update(|h| {
            h.inflight = inflight.len();
            h.background_inflight = bg;
        });
    }

    fn mark_running(&self, id: &str) -> bool {
        self.store
            .write(|tx| {
                // The owner's policy switch is read in the same transaction that starts the task, so a
                // task that is autonomous can never start after the policy was turned off.
                let n = tx.execute(
                    "UPDATE tasks SET state='RUNNING', revision=revision+1 WHERE id=?1 AND state='QUEUED' \
                     AND (origin='owner' OR (SELECT enabled FROM proactive_policy WHERE id=1)=1)",
                    [id],
                )?;
                if n == 0 {
                    let c = tx.execute(
                        "UPDATE tasks SET state='CANCELLED', revision=revision+1 WHERE id=?1 AND state='QUEUED' \
                         AND origin='autonomous' AND (SELECT enabled FROM proactive_policy WHERE id=1)=0",
                        [id],
                    )?;
                    if c == 1 {
                        checkpoint(tx, id, "cancelled: proactive policy is off")?;
                        publish_in(tx, id, "task.cancelled", b"")?;
                    }
                }
                if n == 1 {
                    checkpoint(tx, id, "dispatched")?;
                    publish_in(tx, id, "task.running", b"")?;
                }
                Ok(n)
            })
            .is_ok_and(|n| n == 1)
    }

    fn requeue(&self, id: &str) {
        let _ = self.store.write(|tx| {
            let n = tx.execute(
                "UPDATE tasks SET state='QUEUED', revision=revision+1 WHERE id=?1 AND state='RUNNING'",
                [id],
            )?;
            if n == 1 {
                publish_in(tx, id, "task.requeued", b"")?;
            }
            Ok(())
        });
    }

    /// Apply the effect of a completed task exactly once: state change and event in one transaction.
    fn complete(&self, id: &str, result: &str) {
        let _ = self.store.write(|tx| {
            let n = tx.execute(
                "UPDATE tasks SET state='DONE', revision=revision+1 WHERE id=?1 AND state!='DONE'",
                [id],
            )?;
            if n == 1 {
                publish_in(tx, id, "task.done", result.as_bytes())?;
                checkpoint(tx, id, "done")?;
            }
            Ok(())
        });
    }

    /// Mark a task whose deadline passed (queued or running) and record it once. Returns true if this
    /// call changed the state.
    fn expire(&self, id: &str) -> bool {
        self.store
            .write(|tx| {
                let n = tx.execute(
                    "UPDATE tasks SET state='DEADLINE_EXCEEDED', revision=revision+1 WHERE id=?1 AND state IN ('QUEUED','RUNNING')",
                    [id],
                )?;
                if n == 1 {
                    publish_in(tx, id, "task.deadline_exceeded", b"")?;
                    checkpoint(tx, id, "deadline-exceeded")?;
                }
                Ok(n == 1)
            })
            .unwrap_or(false)
    }

    /// Deadline enforcement: queued tasks past their deadline are expired without ever reaching the
    /// worker; running ones are cancelled at the worker and expired. Late results are ignored.
    /// Owner requests to pause and resume running tasks: pass them to the worker, and give a worker
    /// that does not understand `PAUSE` five seconds before the task goes back to running.
    async fn control(&self, stdin: &mut ChildStdin, inflight: &[Task]) -> bool {
        let ids = |state: &'static str| -> Vec<String> {
            self.store
                .read(|c| {
                    c.prepare("SELECT id FROM tasks WHERE state=?1")?
                        .query_map([state], |r| r.get(0))?
                        .collect()
                })
                .unwrap_or_default()
        };
        for id in ids("PAUSE_REQUESTED") {
            if !inflight.iter().any(|t| t.id == id) {
                continue;
            }
            if stdin
                .write_all(format!("PAUSE {id}\n").as_bytes())
                .await
                .is_err()
            {
                return false;
            }
            let _ = self.store.write(|tx| {
                let n = tx.execute("UPDATE tasks SET state='PAUSING', revision=revision+1 WHERE id=?1 AND state='PAUSE_REQUESTED'", [&id])?;
                if n == 1 {
                    publish_in(tx, &id, "task.pause_sent", b"")?;
                }
                Ok(())
            });
        }
        for id in ids("RESUME_REQUESTED") {
            if inflight.iter().any(|t| t.id == id)
                && stdin
                    .write_all(format!("RESUME {id}\n").as_bytes())
                    .await
                    .is_err()
            {
                return false;
            }
            let _ = self.store.write(|tx| {
                let n = tx.execute("UPDATE tasks SET state='RUNNING', revision=revision+1 WHERE id=?1 AND state='RESUME_REQUESTED'", [&id])?;
                if n == 1 {
                    publish_in(tx, &id, "task.resumed", b"")?;
                }
                Ok(())
            });
        }
        let now = jarvis_contracts::now_unix_ms();
        for id in ids("PAUSING") {
            let sent: i64 = self
                .store
                .read(|c| {
                    c.query_row(
                        "SELECT COALESCE(MAX(created_at), 0) FROM events WHERE aggregate_id=?1 AND kind='task.pause_sent'",
                        [&id],
                        |r| r.get(0),
                    )
                })
                .unwrap_or(now);
            if now - sent > 5_000 {
                let _ = self.store.write(|tx| {
                    let n = tx.execute("UPDATE tasks SET state='RUNNING', revision=revision+1 WHERE id=?1 AND state='PAUSING'", [&id])?;
                    if n == 1 {
                        publish_in(tx, &id, "task.pause_unsupported", b"")?;
                    }
                    Ok(())
                });
            }
        }
        true
    }

    async fn enforce_deadlines(&self, stdin: &mut ChildStdin, inflight: &mut Vec<Task>) -> bool {
        if !self.control(stdin, inflight).await {
            return false;
        }
        // Owner cancellations of running tasks: tell the worker, then record the outcome.
        let asked: Vec<String> = self
            .store
            .read(|c| {
                c.prepare("SELECT id FROM tasks WHERE state='CANCEL_REQUESTED'")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap_or_default();
        for id in asked {
            if let Some(pos) = inflight.iter().position(|t| t.id == id) {
                inflight.remove(pos);
                if stdin
                    .write_all(format!("CANCEL {id}\n").as_bytes())
                    .await
                    .is_err()
                {
                    return false;
                }
                self.publish_inflight(inflight);
            }
            let _ = self.store.write(|tx| {
                let n = tx.execute(
                    "UPDATE tasks SET state='CANCELLED', revision=revision+1 WHERE id=?1 AND state='CANCEL_REQUESTED'",
                    [&id],
                )?;
                if n == 1 {
                    publish_in(tx, &id, "task.cancelled", b"")?;
                    checkpoint(tx, &id, "cancelled by the owner")?;
                }
                Ok(())
            });
        }
        let now = jarvis_contracts::now_unix_ms();
        let queued: Vec<String> = self
            .store
            .read(|c| {
                c.prepare("SELECT id FROM tasks WHERE state='QUEUED' AND deadline <= ?1")?
                    .query_map([now], |r| r.get(0))?
                    .collect()
            })
            .unwrap_or_default();
        for id in queued {
            if self.expire(&id) {
                self.log
                    .log("warn", &format!("task {id} expired while queued"));
            }
        }
        let late: Vec<String> = inflight
            .iter()
            .filter(|t| t.deadline_ms <= now)
            .map(|t| t.id.clone())
            .collect();
        for id in late {
            if let Some(pos) = inflight.iter().position(|t| t.id == id) {
                inflight.remove(pos);
            }
            if self.expire(&id) {
                self.log.log(
                    "warn",
                    &format!("task {id} exceeded its deadline; cancelling at the worker"),
                );
            }
            if stdin
                .write_all(format!("CANCEL {id}\n").as_bytes())
                .await
                .is_err()
            {
                return false;
            }
            self.publish_inflight(inflight);
        }
        true
    }

    async fn dispatch(&self, stdin: &mut ChildStdin, inflight: &mut Vec<Task>, t: Task) -> bool {
        if t.deadline_ms <= jarvis_contracts::now_unix_ms() {
            self.expire(&t.id);
            return true; // too late to start: never sent to the worker
        }
        if !self.mark_running(&t.id) {
            return true; // already finished or unknown: nothing to run
        }
        let line = format!("TASK {} {}\n", t.id, t.payload);
        inflight.push(t);
        self.publish_inflight(inflight);
        stdin.write_all(line.as_bytes()).await.is_ok()
    }

    /// Handle a worker proposal. Completed effects are replayed from the durable log, never re-run;
    /// an intent without a result is ambiguous and is never executed again automatically.
    fn propose(&self, task_id: &str, tool: &str, arg: &str) -> &'static str {
        let hash = sha_hex(arg.as_bytes());
        let existing: Option<String> = self
            .store
            .read(|c| {
                c.query_row(
                    "SELECT status FROM effect_log WHERE task_id=?1 AND tool=?2 AND arg_hash=?3",
                    (task_id, tool, &hash),
                    |r| r.get(0),
                )
            })
            .ok();
        match existing.as_deref() {
            Some("DONE") => return "ALLOWED",
            Some(_) => return "AMBIGUOUS",
            None => {}
        }
        if self.gate.authorize("worker", tool, arg).is_err() {
            // Allowed only with the owner's approval? Put exactly this action in front of them.
            if let Some(risk) =
                self.gate
                    .requires_approval("worker", tool, arg, crate::policy::Provenance::Trusted)
            {
                let asked = crate::approvals::request(
                    &self.store,
                    self.notifier.as_ref(),
                    &|t| self.screen.classify(t) == jarvis_privacy::Class::Restricted,
                    &crate::approvals::Ask {
                        actor: "worker",
                        tool,
                        target: arg,
                        risk: &risk,
                        summary: &format!("Run {tool} on the target shown"),
                        task_id: Some(task_id),
                    },
                );
                if asked.is_ok() {
                    return "NEEDS_APPROVAL";
                }
            }
            return "DENIED";
        }
        let logged = self.store.write(|tx| {
            tx.execute(
                "INSERT INTO effect_log(id, task_id, tool, arg_hash, status, created_at) VALUES (?1, ?2, ?3, ?4, 'INTENT', ?5)",
                (jarvis_contracts::new_uuid(), task_id, tool, &hash, jarvis_contracts::now_unix_ms()),
            )?;
            checkpoint(tx, task_id, &format!("effect:intent:{tool}"))
        });
        if logged.is_err() {
            return "DENIED"; // no durable intent, no effect
        }
        let outcome = tokio::task::block_in_place(|| self.gate.execute(tool, arg));
        match outcome {
            Ok(out) => {
                let _ = self.store.write(|tx| {
                    tx.execute(
                        "UPDATE effect_log SET status='DONE', result_hash=?4, completed_at=?5 WHERE task_id=?1 AND tool=?2 AND arg_hash=?3",
                        (task_id, tool, &hash, sha_hex(out.as_bytes()), jarvis_contracts::now_unix_ms()),
                    )?;
                    checkpoint(tx, task_id, &format!("effect:done:{tool}"))
                });
                "ALLOWED"
            }
            Err(_) => "AMBIGUOUS", // intent stays: the tool may or may not have taken effect
        }
    }

    async fn on_line(
        &self,
        line: &str,
        inflight: &mut Vec<Task>,
        stdin: &mut ChildStdin,
        last_pong: &mut Instant,
        violations: &mut u64,
    ) -> Flow {
        if line == "PONG" {
            *last_pong = Instant::now();
        } else if let Some(rest) = line.strip_prefix("DONE ") {
            let (id, result) = rest.split_once(' ').unwrap_or((rest, ""));
            if let Some(pos) = inflight.iter().position(|t| t.id == id) {
                inflight.remove(pos);
                self.complete(id, result);
                self.publish_inflight(inflight);
            } else {
                self.shared.update(|h| h.duplicate_done += 1); // repeated or never-dispatched: ignored
            }
        } else if let Some(rest) = line.strip_prefix("PROGRESS ") {
            // PROGRESS <task> <percent> <note>: what a running task reports about itself.
            let mut it = rest.splitn(3, ' ');
            let (id, pct, note) = (
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
            );
            let pct: Option<i64> = pct.parse().ok().filter(|p| (0..=100).contains(p));
            let note: String = note.chars().filter(|c| !c.is_control()).take(200).collect();
            match (pct, inflight.iter().any(|t| t.id == id)) {
                (Some(p), true) => {
                    let _ = self.store.write(|tx| {
                        let n: i64 = tx.query_row("SELECT COUNT(*) FROM task_progress WHERE task_id=?1", [id], |r| r.get(0))?;
                        if n < 500 {
                            tx.execute(
                                "INSERT INTO task_progress(task_id, percent, note, created_at) VALUES (?1, ?2, ?3, ?4)",
                                (id, p, &note, jarvis_contracts::now_unix_ms()),
                            )?;
                            publish_in(tx, id, "task.progress", format!("{p}:{note}").as_bytes())?;
                        }
                        Ok(())
                    });
                }
                _ => {
                    *violations += 1;
                    self.shared.update(|h| h.protocol_violations += 1);
                }
            }
        } else if let Some(id) = line.strip_prefix("PAUSED ") {
            let _ = self.store.write(|tx| {
                let n = tx.execute("UPDATE tasks SET state='PAUSED', revision=revision+1 WHERE id=?1 AND state IN ('PAUSING','PAUSE_REQUESTED')", [id])?;
                if n == 1 {
                    publish_in(tx, id, "task.paused", b"")?;
                }
                Ok(())
            });
        } else if line.starts_with("RESUMED ") {
            // Acknowledgement only: the state was already set when the owner asked.
        } else if let Some(rest) = line.strip_prefix("PROPOSE ") {
            let mut it = rest.splitn(3, ' ');
            let (task_id, tool, arg) = (
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
                it.next().unwrap_or(""),
            );
            let reply = if inflight.iter().any(|t| t.id == task_id) {
                self.propose(task_id, tool, arg)
            } else {
                *violations += 1;
                self.shared.update(|h| h.protocol_violations += 1);
                "DENIED"
            };
            if reply == "AMBIGUOUS" {
                if let Some(pos) = inflight.iter().position(|t| t.id == task_id) {
                    inflight.remove(pos);
                    let _ = self
                        .store
                        .write(|tx| open_reconciliation(tx, task_id, "tool effect is ambiguous"));
                    self.publish_inflight(inflight);
                }
            }
            if stdin
                .write_all(format!("REPLY {task_id} {reply}\n").as_bytes())
                .await
                .is_err()
            {
                return Flow::Stop;
            }
        } else {
            *violations += 1;
            self.shared.update(|h| h.protocol_violations += 1);
        }
        if *violations > MAX_VIOLATIONS {
            return Flow::Incident(
                "worker.protocol_violations",
                format!("{} protocol violations in one worker session", *violations),
            );
        }
        Flow::Continue
    }

    async fn session(
        &self,
        mut child: Child,
        rx: &mut mpsc::Receiver<Task>,
        rx_bg: &mut mpsc::Receiver<Task>,
        redo: &mut VecDeque<Task>,
        governor: &mut Governor,
        cancel: &CancellationToken,
    ) -> End {
        let started = Instant::now();
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill().await;
            return End::Died(started.elapsed());
        };
        let mut lines = BufReader::new(stdout).lines();
        let ready = tokio::time::timeout(
            Duration::from_millis(self.cfg.ready_timeout_ms),
            lines.next_line(),
        )
        .await;
        let leaks = match ready {
            Ok(Ok(Some(l))) if l.starts_with("READY") => l
                .split("envleaks=")
                .nth(1)
                .and_then(|v| v.trim().parse::<usize>().ok()),
            other => {
                let why = match other {
                    Err(_) => "timed out waiting for READY".to_string(),
                    Ok(Err(e)) => format!("read error {:?}", e.kind()),
                    Ok(Ok(None)) => "output closed before READY".to_string(),
                    Ok(Ok(Some(_))) => "unexpected first line".to_string(),
                };
                self.log
                    .log("error", &format!("worker did not become ready: {why}"));
                let _ = child.kill().await;
                return End::Died(started.elapsed());
            }
        };
        let pid = child.id();
        self.shared.update(|h| {
            h.worker_pid = pid;
            h.worker_env_leaks = leaks;
        });
        self.log.log("info", &format!("worker ready pid={pid:?}"));
        let _ = self.shared.lifecycle.set(State::Ready);

        let mut inflight: Vec<Task> = Vec::new();
        let mut hb = tokio::time::interval(Duration::from_millis(self.cfg.hb_interval_ms));
        hb.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_pong = Instant::now();
        let mut violations = 0u64;
        let mut incident: Option<(&'static str, String)> = None;
        let mut death = "unknown";
        let hb_timeout = Duration::from_millis(self.cfg.hb_timeout_ms);
        let mut sample = tokio::time::interval(Duration::from_millis(self.cfg.sample_interval_ms));
        sample.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        let cancelled = 'run: loop {
            let lim = limits(governor.level(), self.cfg.max_active);
            let bg_inflight = |v: &[Task]| {
                v.iter()
                    .filter(|t| t.priority == Priority::Background)
                    .count()
            };
            // Redelivered work first, oldest first, skipping background tasks the level does not allow.
            while inflight.len() < lim.total {
                let bg = bg_inflight(&inflight);
                let Some(pos) = redo
                    .iter()
                    .position(|t| t.priority == Priority::Interactive || bg < lim.background)
                else {
                    break;
                };
                let Some(t) = redo.remove(pos) else { break };
                if !self.dispatch(&mut stdin, &mut inflight, t).await {
                    death = "task could not be written";
                    break 'run false;
                }
            }
            let (can_interactive, can_background) = (
                inflight.len() < lim.total,
                inflight.len() < lim.total && bg_inflight(&inflight) < lim.background,
            );
            tokio::select! {
                () = cancel.cancelled() => break 'run true,
                line = lines.next_line() => match line {
                    Ok(Some(l)) => match self.on_line(&l, &mut inflight, &mut stdin, &mut last_pong, &mut violations).await {
                        Flow::Continue => {}
                        Flow::Stop => { death = "reply could not be written"; break 'run false }
                        Flow::Incident(k, d) => { incident = Some((k, d)); death = "incident"; break 'run false; }
                    },
                    _ => { death = "worker output closed (process exited)"; break 'run false } // EOF or read error
                },
                _ = hb.tick() => {
                    if last_pong.elapsed() > hb_timeout {
                        death = "heartbeat timeout";
                        break 'run false; // unresponsive: treated as a crash
                    }
                    if stdin.write_all(b"PING\n").await.is_err() {
                        death = "ping could not be written";
                        break 'run false;
                    }
                    if !self.enforce_deadlines(&mut stdin, &mut inflight).await {
                        death = "cancel could not be written";
                        break 'run false;
                    }
                    // Resource limits, enforced by the supervisor (polled, not kernel-enforced).
                    if let Some(pid) = pid {
                        let (rss, cpu) = tokio::task::block_in_place(|| {
                            (
                                self.cfg.max_rss_mib.and_then(|_| rss_kib(pid)),
                                self.cfg.max_cpu_seconds.and_then(|_| cpu_seconds(pid)),
                            )
                        });
                        if let (Some(r), Some(max)) = (rss, self.cfg.max_rss_mib) {
                            if r > max.saturating_mul(1024) {
                                death = "memory limit exceeded";
                                break 'run false;
                            }
                        }
                        if let (Some(c), Some(max)) = (cpu, self.cfg.max_cpu_seconds) {
                            if c > max as f64 {
                                death = "cpu limit exceeded";
                                break 'run false;
                            }
                        }
                    }
                }
                _ = sample.tick() => {
                    let signals = self.probe.read();
                    let before = governor.level();
                    let now = governor.observe(&signals);
                    if now != before {
                        self.log.log("warn", &format!("throttle level {} -> {} (pressure={:?} thermal={:?} swap={}MiB)", before.as_str(), now.as_str(), signals.pressure, signals.thermal, signals.swap_used_mib));
                    }
                    self.shared.update(|h| {
                        h.level = now;
                        if now != before { h.level_changes += 1; }
                        h.signals = Some(signals);
                    });
                }
                t = rx.recv(), if can_interactive => match t {
                    Some(t) => {
                        if !self.dispatch(&mut stdin, &mut inflight, t).await { death = "task could not be written"; break 'run false; }
                    }
                    None => break 'run true,
                },
                t = rx_bg.recv(), if can_background => match t {
                    Some(t) => {
                        if !self.dispatch(&mut stdin, &mut inflight, t).await { death = "task could not be written"; break 'run false; }
                    }
                    None => break 'run true,
                },
            }
        };
        if cancelled {
            let _ = stdin.write_all(b"EXIT\n").await;
        } else {
            self.log.log("warn", &format!("worker stopped: {death}"));
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
        // Work that was in flight is not lost: it returns to QUEUED and is redelivered (at-least-once);
        // completion is idempotent, so redelivery cannot duplicate an effect.
        for t in inflight.drain(..).rev() {
            self.requeue(&t.id);
            redo.push_front(t);
        }
        self.shared.update(|h| {
            h.inflight = 0;
            h.background_inflight = 0;
        });
        if cancelled {
            End::Cancelled
        } else if let Some((kind, detail)) = incident {
            End::Incident(kind, detail)
        } else {
            End::Died(started.elapsed())
        }
    }
}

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
use jarvis_privacy::log::RedactingLog;
use jarvis_store::{events::publish_in, Store};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct Task {
    pub id: String,
    pub payload: String,
}

#[derive(Debug, Clone, Default)]
pub struct Health {
    pub worker_pid: Option<u32>,
    pub restarts: u32,
    pub inflight: usize,
    pub quarantined: bool,
    pub duplicate_done: u64,
    pub protocol_violations: u64,
    /// Number of `JARVIS_*` environment variables visible to the worker (must be 0).
    pub worker_env_leaks: Option<usize>,
    pub last_restart_delay_ms: Option<u64>,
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
    pub async fn run(self, mut rx: mpsc::Receiver<Task>, cancel: CancellationToken) {
        let mut redo: VecDeque<Task> = self.recovered.iter().cloned().collect();
        let mut failures = 0u32;
        loop {
            if cancel.is_cancelled() {
                break;
            }
            let end = match self.spawn() {
                Ok(child) => self.session(child, &mut rx, &mut redo, &cancel).await,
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
                        .safe_mode(kind, &detail, &mut rx, &mut redo, &cancel)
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
                    .safe_mode("worker.crash_loop", &detail, &mut rx, &mut redo, &cancel)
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
        redo: &mut VecDeque<Task>,
        cancel: &CancellationToken,
    ) -> bool {
        self.shared.update(|h| h.quarantined = true);
        let _ = self.shared.lifecycle.set(State::Degraded);
        while rx.try_recv().is_ok() {}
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
        // Clean environment: the worker gets no tokens, paths or credentials from the core.
        Command::new(&self.cfg.worker_path)
            .env_clear()
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| ())
    }

    fn mark_running(&self, id: &str) -> bool {
        self.store
            .write(|tx| {
                let n = tx.execute("UPDATE tasks SET state='RUNNING', revision=revision+1 WHERE id=?1 AND state='QUEUED'", [id])?;
                if n == 1 {
                    checkpoint(tx, id, "dispatched")?;
                }
                Ok(n)
            })
            .is_ok_and(|n| n == 1)
    }

    fn requeue(&self, id: &str) {
        let _ = self.store.write(|tx| tx.execute("UPDATE tasks SET state='QUEUED', revision=revision+1 WHERE id=?1 AND state='RUNNING'", [id]));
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

    async fn dispatch(&self, stdin: &mut ChildStdin, inflight: &mut Vec<Task>, t: Task) -> bool {
        if !self.mark_running(&t.id) {
            return true; // already finished or unknown: nothing to run
        }
        let line = format!("TASK {} {}\n", t.id, t.payload);
        inflight.push(t);
        self.shared.update(|h| h.inflight = inflight.len());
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
            Some("DONE") => return "REPLY ALLOWED",
            Some(_) => return "REPLY AMBIGUOUS",
            None => {}
        }
        if self.gate.authorize("worker", tool, arg).is_err() {
            return "REPLY DENIED";
        }
        let logged = self.store.write(|tx| {
            tx.execute(
                "INSERT INTO effect_log(id, task_id, tool, arg_hash, status, created_at) VALUES (?1, ?2, ?3, ?4, 'INTENT', ?5)",
                (jarvis_contracts::new_uuid(), task_id, tool, &hash, jarvis_contracts::now_unix_ms()),
            )?;
            checkpoint(tx, task_id, &format!("effect:intent:{tool}"))
        });
        if logged.is_err() {
            return "REPLY DENIED"; // no durable intent, no effect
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
                "REPLY ALLOWED"
            }
            Err(_) => "REPLY AMBIGUOUS", // intent stays: the tool may or may not have taken effect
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
                self.shared.update(|h| h.inflight = inflight.len());
            } else {
                self.shared.update(|h| h.duplicate_done += 1); // repeated or never-dispatched: ignored
            }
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
                "REPLY DENIED"
            };
            if reply == "REPLY AMBIGUOUS" {
                if let Some(pos) = inflight.iter().position(|t| t.id == task_id) {
                    inflight.remove(pos);
                    let _ = self
                        .store
                        .write(|tx| open_reconciliation(tx, task_id, "tool effect is ambiguous"));
                    self.shared.update(|h| h.inflight = inflight.len());
                }
            }
            if stdin
                .write_all(format!("{reply}\n").as_bytes())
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
        redo: &mut VecDeque<Task>,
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
            _ => {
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
        let hb_timeout = Duration::from_millis(self.cfg.hb_timeout_ms);

        let cancelled = 'run: loop {
            while inflight.len() < self.cfg.max_active {
                let Some(t) = redo.pop_front() else { break };
                if !self.dispatch(&mut stdin, &mut inflight, t).await {
                    break 'run false;
                }
            }
            tokio::select! {
                () = cancel.cancelled() => break 'run true,
                line = lines.next_line() => match line {
                    Ok(Some(l)) => match self.on_line(&l, &mut inflight, &mut stdin, &mut last_pong, &mut violations).await {
                        Flow::Continue => {}
                        Flow::Stop => break 'run false,
                        Flow::Incident(k, d) => { incident = Some((k, d)); break 'run false; }
                    },
                    _ => break 'run false, // EOF or read error: worker is gone
                },
                _ = hb.tick() => {
                    if last_pong.elapsed() > hb_timeout || stdin.write_all(b"PING\n").await.is_err() {
                        break 'run false; // unresponsive: treated as a crash
                    }
                }
                t = rx.recv(), if inflight.len() < self.cfg.max_active => match t {
                    Some(t) => {
                        if !self.dispatch(&mut stdin, &mut inflight, t).await { break 'run false; }
                    }
                    None => break 'run true,
                },
            }
        };
        if cancelled {
            let _ = stdin.write_all(b"EXIT\n").await;
        }
        let _ = child.kill().await;
        let _ = child.wait().await;
        // Work that was in flight is not lost: it returns to QUEUED and is redelivered (at-least-once);
        // completion is idempotent, so redelivery cannot duplicate an effect.
        for t in inflight.drain(..).rev() {
            self.requeue(&t.id);
            redo.push_front(t);
        }
        self.shared.update(|h| h.inflight = 0);
        if cancelled {
            End::Cancelled
        } else if let Some((kind, detail)) = incident {
            End::Incident(kind, detail)
        } else {
            End::Died(started.elapsed())
        }
    }
}

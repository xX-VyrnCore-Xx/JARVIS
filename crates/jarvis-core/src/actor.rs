//! Worker supervisor (REQ-SYSTEM-CORE-001/003, REQ-ARCHITECTURE-001/002).
//!
//! One actor owns the worker child process, the bounded dispatch queue and in-flight bookkeeping.
//! A worker only *proposes*: it reports results and tool proposals over a line protocol; the core
//! records state, applies effects exactly once and decides every privileged action via [`Gate`].

use crate::lifecycle::{Lifecycle, State};
use crate::policy::Gate;
use crate::CoreConfig;
use jarvis_store::{events::publish_in, Store};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::mpsc;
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
}

pub(crate) struct Actor {
    pub cfg: Arc<CoreConfig>,
    pub shared: Arc<Shared>,
    pub store: Arc<Store>,
    pub gate: Gate,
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
        let mut redo: VecDeque<Task> = VecDeque::new();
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
                // Crash loop: stop restarting, stay up and report DEGRADED (quarantine slice adds notification).
                self.shared.update(|h| h.quarantined = true);
                cancel.cancelled().await;
                break;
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
            .write(|tx| tx.execute("UPDATE tasks SET state='RUNNING', revision=revision+1 WHERE id=?1 AND state='QUEUED'", [id]))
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

    async fn on_line(
        &self,
        line: &str,
        inflight: &mut Vec<Task>,
        stdin: &mut ChildStdin,
        last_pong: &mut Instant,
    ) -> bool {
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
            let (tool, arg) = rest.split_once(' ').unwrap_or((rest, ""));
            let reply = if self.gate.run("worker", tool, arg).is_ok() {
                "REPLY ALLOWED\n"
            } else {
                "REPLY DENIED\n"
            };
            return stdin.write_all(reply.as_bytes()).await.is_ok();
        } else {
            self.shared.update(|h| h.protocol_violations += 1);
        }
        true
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
        let _ = self.shared.lifecycle.set(State::Ready);

        let mut inflight: Vec<Task> = Vec::new();
        let mut hb = tokio::time::interval(Duration::from_millis(self.cfg.hb_interval_ms));
        hb.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_pong = Instant::now();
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
                    Ok(Some(l)) => {
                        if !self.on_line(&l, &mut inflight, &mut stdin, &mut last_pong).await { break 'run false; }
                    }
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
        } else {
            End::Died(started.elapsed())
        }
    }
}

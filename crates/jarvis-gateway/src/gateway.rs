//! The gateway: route, prepare the request for its destination, call with bounded retry, fail over
//! before any output has been delivered, and keep the circuit breakers and transfer records honest.

use crate::adapter::{Cancel, ErrKind};
use crate::registry::{Kind, Registry};
use crate::router::{self, BudgetCtx, BudgetView, Decision, Reject, RouteInput, Weights};
use crate::types::{Chunk, GenRequest, Message, Money, Role, Usage};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::egress::{Destination, Egress, TransferRecord};
use jarvis_privacy::log::RedactingLog;
use jarvis_store::Store;
use std::sync::Arc;

pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        u64::try_from(jarvis_contracts::now_unix_ms()).unwrap_or(0)
    }
}

pub trait Sleeper: Send + Sync {
    fn sleep_ms(&self, ms: u64);
}

pub struct ThreadSleeper;

impl Sleeper for ThreadSleeper {
    fn sleep_ms(&self, ms: u64) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Where transfer metadata goes. A cloud call is only made after the record was stored.
pub trait TransferSink: Send + Sync {
    fn record(&self, r: &TransferRecord) -> Result<(), JarvisError>;
}

pub struct StoreSink(pub Arc<Store>);

impl TransferSink for StoreSink {
    fn record(&self, r: &TransferRecord) -> Result<(), JarvisError> {
        jarvis_privacy::egress::record_transfer(&self.0, r)
    }
}

pub trait LogSink: Send + Sync {
    fn log(&self, level: &str, msg: &str);
}

impl LogSink for RedactingLog {
    fn log(&self, level: &str, msg: &str) {
        RedactingLog::log(self, level, msg);
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RetryCfg {
    /// Attempts per provider for transient failures.
    pub max_attempts: u32,
    pub base_ms: u64,
    pub cap_ms: u64,
    /// How long a provider that reported exhausted quota is skipped.
    pub exhausted_window_ms: u64,
}

impl Default for RetryCfg {
    fn default() -> Self {
        Self {
            max_attempts: 2,
            base_ms: 100,
            cap_ms: 2_000,
            exhausted_window_ms: 60_000,
        }
    }
}

#[derive(Default)]
pub struct Options {
    pub override_provider: Option<String>,
    pub cancel: Cancel,
    /// Absolute deadline on the gateway clock.
    pub deadline_ms: Option<u64>,
    /// Who is calling, for per-agent and per-task budgets.
    pub agent: String,
    pub task_id: String,
}

#[derive(Debug)]
pub struct Outcome {
    pub provider: String,
    pub text: String,
    pub usage: Option<Usage>,
    pub cost: Option<Money>,
    pub decision: Decision,
    pub attempts: u32,
    pub failovers: u32,
}

pub struct Gateway {
    pub registry: Registry,
    pub egress: Egress,
    pub budget: Arc<dyn BudgetView>,
    pub transfers: Arc<dyn TransferSink>,
    pub log: Option<Arc<dyn LogSink>>,
    pub clock: Arc<dyn Clock>,
    pub sleeper: Arc<dyn Sleeper>,
    pub weights: Weights,
    pub retry: RetryCfg,
    pub cloud_enabled: bool,
}

fn err(code: ErrorCode, msg: impl Into<String>) -> JarvisError {
    JarvisError::new(code, msg)
}

impl Gateway {
    fn note(&self, level: &str, msg: &str) {
        if let Some(l) = &self.log {
            l.log(level, msg);
        }
    }

    /// The request as a cloud provider may see it: restricted history withheld, confidential
    /// fields redacted when the provider's policy allows them at all.
    fn for_cloud(
        &self,
        id: &str,
        req: &GenRequest,
    ) -> Result<(GenRequest, TransferRecord), JarvisError> {
        let history = req.history();
        let hist_text: Vec<String> = history.iter().map(|m| m.text.clone()).collect();
        let p = self.egress.prepare(
            &Destination::Cloud(id.into()),
            &req.system(),
            &hist_text,
            req.current(),
        )?;
        let mut messages = Vec::new();
        if !p.system.is_empty() {
            messages.push(Message::new(Role::System, &p.system));
        }
        for (m, t) in history.iter().zip(&p.history) {
            messages.push(Message::new(m.role, t));
        }
        messages.push(Message::new(Role::User, &p.current));
        Ok((
            GenRequest {
                messages,
                ..req.clone()
            },
            p.record,
        ))
    }

    pub fn generate(
        &self,
        req: &GenRequest,
        opts: &Options,
        on_chunk: &mut dyn FnMut(&Chunk),
    ) -> Result<Outcome, JarvisError> {
        let now = self.clock.now_ms();
        let decision = router::decide(
            &self.registry,
            &self.weights,
            &RouteInput {
                req,
                classifier: self.egress.classifier(),
                budget: self.budget.as_ref(),
                agent: &opts.agent,
                task_id: &opts.task_id,
                override_provider: opts.override_provider.as_deref(),
                cloud_enabled: self.cloud_enabled,
                now,
            },
        );
        self.note("info", &format!("route {}", decision.summary()));
        let ranked: Vec<String> = decision.ranked().into_iter().map(str::to_string).collect();
        if ranked.is_empty() {
            let policy = opts
                .override_provider
                .as_deref()
                .and_then(|o| decision.rejection(o))
                .is_some_and(Reject::is_policy);
            let reasons: Vec<String> = decision
                .candidates
                .iter()
                .filter_map(|c| c.verdict.err().map(|r| format!("{}:{r}", c.id)))
                .collect();
            let code = if policy {
                ErrorCode::PermissionDenied
            } else {
                ErrorCode::CapabilityUnavailable
            };
            return Err(err(
                code,
                format!("no eligible provider ({})", reasons.join(", ")),
            ));
        }
        let (mut attempts, mut failovers) = (0u32, 0u32);
        // The last reason a provider gave up, so the owner is told why and not only that it failed.
        let mut last_reason = String::new();
        let (mut text, mut usage, mut delivered) = (String::new(), None::<Usage>, false);
        for id in &ranked {
            let Some(entry) = self.registry.get(id) else {
                continue;
            };
            let is_cloud = entry.info.kind == Kind::Cloud;
            let prepared = if is_cloud {
                match self
                    .for_cloud(id, req)
                    .and_then(|(r, rec)| self.transfers.record(&rec).map(|()| r))
                {
                    Ok(r) => r,
                    Err(e) => {
                        self.note(
                            "warn",
                            &format!(
                                "skip {id}: cannot prepare an auditable cloud request ({})",
                                e.code.as_str()
                            ),
                        );
                        continue;
                    }
                }
            } else {
                req.clone()
            };
            let mut tries = 0u32;
            'provider: loop {
                if opts.cancel.is_cancelled() {
                    return Err(err(ErrorCode::InvalidArgument, "cancelled by the caller"));
                }
                let t = self.clock.now_ms();
                if opts.deadline_ms.is_some_and(|d| t >= d) {
                    return Err(err(
                        ErrorCode::DeadlineExceeded,
                        "deadline exceeded before a provider answered",
                    ));
                }
                if !self.registry.allow(id, t) {
                    self.note("info", &format!("skip {id}: circuit open"));
                    break 'provider;
                }
                // Claim the worst-case cost atomically before anything is sent; every exit below either
                // reconciles it with the real usage or releases it.
                let reservation = if is_cloud {
                    let ctx = BudgetCtx {
                        agent: opts.agent.clone(),
                        task_id: opts.task_id.clone(),
                        model: entry.adapter.model(),
                    };
                    match self
                        .budget
                        .reserve(id, &entry.adapter.estimate(&prepared), &ctx)
                    {
                        Ok(r) => r,
                        Err(v) => {
                            self.note(
                                "warn",
                                &format!("skip {id}: budget {v:?} at reservation time"),
                            );
                            break 'provider;
                        }
                    }
                } else {
                    None
                };
                let settle = |u: Option<Usage>| {
                    if let Some(r) = &reservation {
                        self.budget.reconcile(r, u, entry.info.price.as_ref());
                    }
                };
                let release = || {
                    if let Some(r) = &reservation {
                        self.budget.release(r);
                    }
                };
                tries += 1;
                attempts += 1;
                let failure = match entry.adapter.generate(&prepared, &opts.cancel) {
                    Ok(stream) => {
                        let mut stream_err = None;
                        for item in stream {
                            if opts.cancel.is_cancelled() {
                                if delivered {
                                    settle(usage);
                                } else {
                                    release();
                                }
                                return Err(err(
                                    ErrorCode::InvalidArgument,
                                    "cancelled by the caller",
                                ));
                            }
                            match item {
                                Ok(c) => {
                                    delivered = true;
                                    text.push_str(&c.text);
                                    if c.usage.is_some() {
                                        usage = c.usage;
                                    }
                                    on_chunk(&c);
                                }
                                Err(e) => {
                                    stream_err = Some(e);
                                    break;
                                }
                            }
                        }
                        match stream_err {
                            None => {
                                settle(usage);
                                self.registry
                                    .record_success(id, self.clock.now_ms().saturating_sub(t));
                                let cost = usage
                                    .and_then(|u| entry.info.price.as_ref().map(|p| p.cost(&u)));
                                return Ok(Outcome {
                                    provider: id.clone(),
                                    text,
                                    usage,
                                    cost,
                                    decision,
                                    attempts,
                                    failovers,
                                });
                            }
                            Some(e) if delivered => {
                                // Output was produced (and paid for): charge what is known, else the reservation.
                                settle(usage);
                                // Output already reached the caller: another provider cannot continue it.
                                self.registry
                                    .record_failure(id, e.kind, self.clock.now_ms());
                                self.note(
                                    "error",
                                    &format!("{id} failed mid-stream kind={:?}", e.kind),
                                );
                                return Err(err(ErrorCode::CapabilityUnavailable, format!("provider {id} failed after partial output ({:?}); not retried", e.kind)));
                            }
                            Some(e) => e,
                        }
                    }
                    Err(e) => e,
                };
                release(); // nothing was delivered: the reserved money goes back
                last_reason = format!("{id}: {}", failure.message);
                self.note(
                    "warn",
                    &format!("{id} attempt {tries} failed kind={:?}", failure.kind),
                );
                match failure.kind {
                    ErrKind::Cancelled => {
                        return Err(err(ErrorCode::InvalidArgument, "cancelled by the caller"))
                    }
                    k if k.retryable() => {
                        if tries < self.retry.max_attempts {
                            let wait = self
                                .retry
                                .base_ms
                                .saturating_mul(1u64 << (tries - 1).min(20))
                                .min(self.retry.cap_ms);
                            if opts
                                .deadline_ms
                                .is_some_and(|d| self.clock.now_ms().saturating_add(wait) >= d)
                            {
                                return Err(err(
                                    ErrorCode::DeadlineExceeded,
                                    "deadline exceeded while retrying",
                                ));
                            }
                            self.sleeper.sleep_ms(wait);
                            continue 'provider;
                        }
                        self.registry.record_failure(id, k, self.clock.now_ms());
                        failovers += 1;
                        break 'provider;
                    }
                    ErrKind::QuotaExhausted => {
                        self.registry.mark_exhausted(
                            id,
                            self.clock
                                .now_ms()
                                .saturating_add(self.retry.exhausted_window_ms),
                        );
                        failovers += 1;
                        break 'provider;
                    }
                    ErrKind::Resource => {
                        // Not the provider's fault and not worth tripping its breaker: it just has no
                        // memory right now. Another provider takes the request.
                        failovers += 1;
                        break 'provider;
                    }
                    ErrKind::Auth => {
                        self.registry
                            .record_failure(id, ErrKind::Auth, self.clock.now_ms());
                        failovers += 1;
                        break 'provider;
                    }
                    _ => {
                        return Err(err(
                            ErrorCode::InvalidArgument,
                            format!(
                                "provider {id} rejected the request ({:?}): {}",
                                failure.kind, failure.message
                            ),
                        ))
                    }
                }
            }
        }
        Err(err(
            ErrorCode::CapabilityUnavailable,
            if last_reason.is_empty() {
                format!(
                    "all eligible providers failed (tried {})",
                    ranked.join(", ")
                )
            } else {
                format!(
                    "all eligible providers failed (tried {}); last reason, {last_reason}",
                    ranked.join(", ")
                )
            },
        ))
    }
}

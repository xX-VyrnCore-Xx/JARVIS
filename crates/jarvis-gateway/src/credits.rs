//! Free-credit quotas (owner decision D2, 2026-12-04: NVIDIA NIM on free credits only, no spending).
//! A provider listed here is governed by a quota of requests and tokens per day or month and never
//! by money: nothing is reserved against the money budget and nothing is charged. A provider with
//! no quota row is passed to the inner budget unchanged, which blocks it unless the owner set a
//! money limit, so an enabled but unconfigured cloud provider still fails closed.
//! The ledger holds counts only, never request or response text.

use crate::budget::window_range;
use crate::gateway::Clock;
use crate::router::{BudgetCtx, BudgetVerdict, BudgetView, Reservation};
use crate::types::{Estimate, Price, Usage};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::rusqlite::OptionalExtension;
use jarvis_store::Store;
use std::sync::Arc;

/// Marks a reservation as a free-credit one; the money budget never sees it.
pub const FREE: &str = "FREE";
pub const DEFAULT_TTL_MS: u64 = 10 * 60 * 1000;
const WINDOWS: [&str; 2] = ["day", "month"];

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreditView {
    pub provider: String,
    pub window: String,
    pub requests: u64,
    pub max_requests: u64,
    pub tokens: u64,
    pub max_tokens: u64,
}

pub struct FreeCredits {
    store: Arc<Store>,
    clock: Arc<dyn Clock>,
    inner: Arc<dyn BudgetView>,
    pub ttl_ms: u64,
}

impl FreeCredits {
    pub fn new(store: Arc<Store>, clock: Arc<dyn Clock>, inner: Arc<dyn BudgetView>) -> Self {
        Self {
            store,
            clock,
            inner,
            ttl_ms: DEFAULT_TTL_MS,
        }
    }

    /// Owner action: put `provider` on free credits with these ceilings for one window.
    pub fn set_quota(
        &self,
        provider: &str,
        window: &str,
        max_requests: u64,
        max_tokens: u64,
    ) -> Result<(), JarvisError> {
        if provider.is_empty() || !WINDOWS.contains(&window) {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "a quota needs a provider and a day or month window",
            ));
        }
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO gw_free_quota(provider, window, max_requests, max_tokens) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(provider, window) DO UPDATE SET max_requests = ?3, max_tokens = ?4",
                (provider, window, i(max_requests), i(max_tokens)),
            )
            .map(|_| ())
        })
    }

    /// What has been used and what is left, for the dashboard. Counts only.
    pub fn view(&self) -> Result<Vec<CreditView>, JarvisError> {
        let now = self.clock.now_ms();
        self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT provider, window, max_requests, max_tokens FROM gw_free_quota ORDER BY provider, window",
            )?;
            let quotas = st
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut out = Vec::new();
            for (provider, window, mr, mt) in quotas {
                let (a, b) = window_range(&window, now);
                let (req, tok) = Self::used(c, &provider, a, b, i(now))?;
                out.push(CreditView {
                    provider,
                    window,
                    requests: u64::try_from(req).unwrap_or(0),
                    max_requests: u64::try_from(mr).unwrap_or(0),
                    tokens: u64::try_from(tok).unwrap_or(0),
                    max_tokens: u64::try_from(mt).unwrap_or(0),
                });
            }
            Ok(out)
        })
    }

    fn used(
        c: &jarvis_store::rusqlite::Connection,
        provider: &str,
        from: i64,
        to: i64,
        now: i64,
    ) -> jarvis_store::rusqlite::Result<(i64, i64)> {
        c.query_row(
            "SELECT COUNT(*), COALESCE(SUM(CASE state WHEN 'RECONCILED' THEN input_tokens + output_tokens ELSE est_tokens END), 0)
             FROM gw_free_ledger
             WHERE provider = ?1 AND at >= ?2 AND at < ?3
               AND (state = 'RECONCILED' OR (state = 'RESERVED' AND expires_at > ?4))",
            (provider, from, to, now),
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    fn governed(&self, provider: &str) -> Result<bool, ()> {
        self.store
            .read(|c| {
                c.query_row(
                    "SELECT 1 FROM gw_free_quota WHERE provider = ?1 LIMIT 1",
                    [provider],
                    |_| Ok(()),
                )
                .optional()
                .map(|v| v.is_some())
            })
            .map_err(|_| ())
    }

    /// `Ok(id)` after claiming one request and `est` tokens in every window; `Err` when any is full.
    fn claim(
        &self,
        provider: &str,
        est: &Estimate,
        ctx: &BudgetCtx,
        commit: bool,
    ) -> Result<Option<i64>, BudgetVerdict> {
        let now = self.clock.now_ms();
        let tokens = i(est.input_tokens.saturating_add(est.max_output_tokens));
        let r = self.store.write(|tx| {
            let mut st = tx.prepare(
                "SELECT window, max_requests, max_tokens FROM gw_free_quota WHERE provider = ?1",
            )?;
            let quotas = st
                .query_map([provider], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            drop(st);
            for (window, max_req, max_tok) in quotas {
                let (a, b) = window_range(&window, now);
                let (req, tok) = Self::used(tx, provider, a, b, i(now))?;
                if req + 1 > max_req || tok.saturating_add(tokens) > max_tok {
                    return Ok(Err(()));
                }
            }
            if !commit {
                return Ok(Ok(None));
            }
            tx.execute(
                "INSERT INTO gw_free_ledger(provider, model, agent, task_id, at, est_tokens, input_tokens, output_tokens, state, expires_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, 0, 'RESERVED', ?7)",
                (
                    provider,
                    &ctx.model,
                    &ctx.agent,
                    &ctx.task_id,
                    i(now),
                    tokens,
                    i(now.saturating_add(self.ttl_ms)),
                ),
            )?;
            Ok(Ok(Some(tx.last_insert_rowid())))
        });
        match r {
            Ok(Ok(v)) => Ok(v),
            _ => Err(BudgetVerdict::Exhausted),
        }
    }

    fn settle(&self, r: &Reservation, usage: Option<Usage>, release: bool) {
        let Ok(id) = r.id.parse::<i64>() else { return };
        let _ = self.store.write(|tx| {
            if release {
                tx.execute(
                    "UPDATE gw_free_ledger SET state = 'RELEASED' WHERE id = ?1 AND state = 'RESERVED'",
                    [id],
                )
            } else {
                // Without provider-reported usage the whole estimate is counted, never nothing.
                let (inp, out) = usage.map_or((None, None), |u| {
                    (Some(i(u.input_tokens)), Some(i(u.output_tokens)))
                });
                tx.execute(
                    "UPDATE gw_free_ledger SET state = 'RECONCILED',
                       input_tokens = COALESCE(?2, est_tokens), output_tokens = COALESCE(?3, 0)
                     WHERE id = ?1 AND state = 'RESERVED'",
                    (id, inp, out),
                )
            }
            .map(|_| ())
        });
    }
}

impl BudgetView for FreeCredits {
    fn verdict(&self, provider: &str, est: &Estimate, ctx: &BudgetCtx) -> BudgetVerdict {
        match self.governed(provider) {
            Err(()) => BudgetVerdict::Exhausted,
            Ok(false) => self.inner.verdict(provider, est, ctx),
            Ok(true) => match self.claim(provider, est, ctx, false) {
                Ok(_) => BudgetVerdict::Ok,
                Err(v) => v,
            },
        }
    }

    fn reserve(
        &self,
        provider: &str,
        est: &Estimate,
        ctx: &BudgetCtx,
    ) -> Result<Option<Reservation>, BudgetVerdict> {
        match self.governed(provider) {
            Err(()) => Err(BudgetVerdict::Exhausted),
            Ok(false) => self.inner.reserve(provider, est, ctx),
            Ok(true) => {
                let id = self.claim(provider, est, ctx, true)?.unwrap_or(0);
                Ok(Some(Reservation {
                    id: id.to_string(),
                    micros: 0,
                    currency: FREE.into(),
                    provider: provider.into(),
                    model: ctx.model.clone(),
                    agent: ctx.agent.clone(),
                    task_id: ctx.task_id.clone(),
                }))
            }
        }
    }

    fn reconcile(&self, r: &Reservation, usage: Option<Usage>, price: Option<&Price>) {
        if r.currency == FREE {
            self.settle(r, usage, false);
        } else {
            self.inner.reconcile(r, usage, price);
        }
    }

    fn release(&self, r: &Reservation) {
        if r.currency == FREE {
            self.settle(r, None, true);
        } else {
            self.inner.release(r);
        }
    }
}

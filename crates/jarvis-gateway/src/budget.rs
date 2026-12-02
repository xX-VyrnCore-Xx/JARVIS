//! Budget accounting (REQ-AI-GATEWAY-003): worst-case cost is reserved atomically before dispatch and
//! reconciled with provider-reported usage afterwards. Budgets apply per period (total), provider,
//! model, agent and task, with concurrency caps. Everything runs inside one IMMEDIATE SQLite
//! transaction on the single writer, so concurrent callers can never overshoot a cap.
//! Unknown price: blocked unless the owner configured a per-request cap. No budget row for the total
//! scope means no budget: nothing is allowed (default 0, fail closed).

use crate::gateway::Clock;
use crate::router::{BudgetCtx, BudgetVerdict, BudgetView, Reservation};
use crate::types::{Estimate, Price, Usage};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::rusqlite::{OptionalExtension, Transaction};
use jarvis_store::Store;
use std::sync::Arc;

pub const DEFAULT_TTL_MS: u64 = 10 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BudgetError {
    /// A budget scope has no room left (names the scope).
    Exhausted(String),
    /// A concurrency cap is reached.
    Busy(String),
    UnknownPrice,
    CurrencyMismatch,
}

impl BudgetError {
    fn verdict(&self) -> BudgetVerdict {
        match self {
            Self::UnknownPrice => BudgetVerdict::UnknownPrice,
            _ => BudgetVerdict::Exhausted,
        }
    }
}

fn i(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn u(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

// ---- UTC calendar windows (no time library needed) ----

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `[start, end)` in Unix milliseconds of the budget window containing `now_ms`.
pub fn window_range(window: &str, now_ms: u64) -> (i64, i64) {
    let day = i64::try_from(now_ms / 86_400_000).unwrap_or(0);
    match window {
        "day" => (day * 86_400_000, (day + 1) * 86_400_000),
        "month" => {
            let (y, m, _) = civil_from_days(day);
            let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            (
                days_from_civil(y, m, 1) * 86_400_000,
                days_from_civil(ny, nm, 1) * 86_400_000,
            )
        }
        _ => (0, i64::MAX),
    }
}

/// SQL filter and bound value that select the rows belonging to one budget scope.
fn scope_filter(scope: &str, table: &str) -> &'static str {
    match (scope, table) {
        ("total", _) => "1=1 AND ?1 IS NOT NULL",
        ("provider", _) => "provider = ?1",
        ("model", _) => "model = ?1",
        ("agent", _) => "agent = ?1",
        (_, _) => "task_id = ?1",
    }
}

pub struct SqlBudget {
    store: Arc<Store>,
    clock: Arc<dyn Clock>,
    /// Safety margin on the estimated cost (our token count is only an estimate).
    pub margin_percent: u64,
    pub ttl_ms: u64,
}

struct Applicable<'a> {
    scope: &'static str,
    subject: &'a str,
}

impl SqlBudget {
    pub fn new(store: Arc<Store>, clock: Arc<dyn Clock>) -> Self {
        Self {
            store,
            clock,
            margin_percent: 25,
            ttl_ms: DEFAULT_TTL_MS,
        }
    }

    pub fn set_budget(
        &self,
        scope: &str,
        subject: &str,
        window: &str,
        currency: &str,
        limit_micros: u64,
        max_concurrent: Option<u32>,
    ) -> Result<(), JarvisError> {
        if !["total", "provider", "model", "agent", "task"].contains(&scope)
            || !["day", "month", "lifetime"].contains(&window)
            || currency.is_empty()
        {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "invalid budget definition",
            ));
        }
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO budgets(scope, subject, window, currency, limit_micros, max_concurrent) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(scope, subject, window) DO UPDATE SET currency=?4, limit_micros=?5, max_concurrent=?6",
                (scope, subject, window, currency, i(limit_micros), max_concurrent.map(i64::from)),
            )
        })?;
        Ok(())
    }

    /// The owner's explicit cost assumption for a provider whose price is unknown.
    pub fn set_price_cap(
        &self,
        provider: &str,
        model: &str,
        currency: &str,
        micros_per_request: u64,
    ) -> Result<(), JarvisError> {
        if micros_per_request == 0 || currency.is_empty() {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "a price cap must be positive and have a currency",
            ));
        }
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO price_caps(provider, model, currency, micros_per_request) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(provider, model) DO UPDATE SET currency=?3, micros_per_request=?4",
                (provider, model, currency, i(micros_per_request)),
            )
        })?;
        Ok(())
    }

    /// Apply the `[budget]` section of the main configuration (monthly limit in currency units).
    pub fn apply_monthly_limit(
        &self,
        monthly_limit: f64,
        currency: &str,
    ) -> Result<(), JarvisError> {
        if !monthly_limit.is_finite() || monthly_limit < 0.0 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "monthly limit must be finite and non-negative",
            ));
        }
        self.set_budget(
            "total",
            "",
            "month",
            currency,
            (monthly_limit * 1_000_000.0).round() as u64,
            None,
        )
    }

    /// Mark reservations whose time is up as expired (a crashed caller must not hold money forever).
    pub fn sweep(&self) -> Result<usize, JarvisError> {
        let now = i(self.clock.now_ms());
        self.store.write(|tx| tx.execute("UPDATE reservations SET state='EXPIRED' WHERE state='RESERVED' AND expires_at <= ?1", [now]))
    }

    /// (spent, reserved) in micros for the total scope over the current month, from one consistent snapshot.
    pub fn totals(&self) -> Result<(u64, u64), JarvisError> {
        let now = self.clock.now_ms();
        let (start, end) = window_range("month", now);
        self.store.read(|c| {
            c.query_row(
                "SELECT (SELECT COALESCE(SUM(micros),0) FROM usage WHERE created_at >= ?1 AND created_at < ?2),
                        (SELECT COALESCE(SUM(micros),0) FROM reservations WHERE state='RESERVED' AND expires_at > ?3)",
                (start, end, i(now)),
                |r| Ok((u(r.get(0)?), u(r.get(1)?))),
            )
        })
    }

    fn check(
        &self,
        tx: &Transaction<'_>,
        provider: &str,
        est: &Estimate,
        ctx: &BudgetCtx,
        insert: bool,
    ) -> jarvis_store::rusqlite::Result<Result<Option<Reservation>, BudgetError>> {
        let now = self.clock.now_ms();
        // Worst-case cost: the verified price, else the owner's explicit cap, else blocked.
        let cost = match &est.max_cost {
            Some(m) => Some((m.micros.saturating_mul(100 + self.margin_percent).div_ceil(100), m.currency.clone())),
            None => tx
                .query_row("SELECT micros_per_request, currency FROM price_caps WHERE provider=?1 AND model=?2", (provider, &ctx.model), |r| Ok((u(r.get::<_, i64>(0)?), r.get::<_, String>(1)?)))
                .optional()?,
        };
        let Some((micros, currency)) = cost else {
            return Ok(Err(BudgetError::UnknownPrice));
        };
        let no_total: i64 = tx.query_row(
            "SELECT COUNT(*) FROM budgets WHERE scope='total'",
            [],
            |r| r.get(0),
        )?;
        if no_total == 0 {
            return Ok(Err(BudgetError::Exhausted(
                "total: no budget configured".into(),
            )));
        }
        let scopes = [
            Applicable {
                scope: "total",
                subject: "",
            },
            Applicable {
                scope: "provider",
                subject: provider,
            },
            Applicable {
                scope: "model",
                subject: &ctx.model,
            },
            Applicable {
                scope: "agent",
                subject: &ctx.agent,
            },
            Applicable {
                scope: "task",
                subject: &ctx.task_id,
            },
        ];
        for sc in scopes
            .iter()
            .filter(|s| s.scope == "total" || !s.subject.is_empty())
        {
            let rows: Vec<(String, String, i64, Option<i64>)> = tx
                .prepare("SELECT window, currency, limit_micros, max_concurrent FROM budgets WHERE scope=?1 AND subject=?2")?
                .query_map((sc.scope, sc.subject), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<Result<_, _>>()?;
            for (window, cur, limit, max_conc) in rows {
                if cur != currency {
                    return Ok(Err(BudgetError::CurrencyMismatch));
                }
                let (start, end) = window_range(&window, now);
                let flt_u = scope_filter(sc.scope, "usage");
                let flt_r = scope_filter(sc.scope, "reservations");
                let bound = if sc.scope == "total" { "x" } else { sc.subject };
                let spent: i64 = tx.query_row(&format!("SELECT COALESCE(SUM(micros),0) FROM usage WHERE created_at >= ?2 AND created_at < ?3 AND {flt_u}"), (bound, start, end), |r| r.get(0))?;
                let reserved: i64 = tx.query_row(&format!("SELECT COALESCE(SUM(micros),0) FROM reservations WHERE state='RESERVED' AND expires_at > ?2 AND {flt_r}"), (bound, i(now)), |r| r.get(0))?;
                if u(spent).saturating_add(u(reserved)).saturating_add(micros) > u(limit) {
                    return Ok(Err(BudgetError::Exhausted(format!(
                        "{}:{}:{window}",
                        sc.scope, sc.subject
                    ))));
                }
                if let Some(mc) = max_conc {
                    let active: i64 = tx.query_row(&format!("SELECT COUNT(*) FROM reservations WHERE state='RESERVED' AND expires_at > ?2 AND {flt_r}"), (bound, i(now)), |r| r.get(0))?;
                    if active >= mc {
                        return Ok(Err(BudgetError::Busy(format!(
                            "{}:{}",
                            sc.scope, sc.subject
                        ))));
                    }
                }
            }
        }
        if !insert {
            return Ok(Ok(None));
        }
        let r = Reservation {
            id: jarvis_contracts::new_uuid(),
            micros,
            currency,
            provider: provider.into(),
            model: ctx.model.clone(),
            agent: ctx.agent.clone(),
            task_id: ctx.task_id.clone(),
        };
        tx.execute(
            "INSERT INTO reservations(id, task_id, agent, provider, model, currency, micros, state, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'RESERVED', ?8, ?9)",
            (&r.id, &r.task_id, &r.agent, &r.provider, &r.model, &r.currency, i(micros), i(now), i(now.saturating_add(self.ttl_ms))),
        )?;
        Ok(Ok(Some(r)))
    }

    /// Atomic reservation with the typed reason when it is refused.
    pub fn try_reserve(
        &self,
        provider: &str,
        est: &Estimate,
        ctx: &BudgetCtx,
    ) -> Result<Reservation, BudgetError> {
        match self
            .store
            .write(|tx| self.check(tx, provider, est, ctx, true))
        {
            Ok(Ok(Some(r))) => Ok(r),
            Ok(Ok(None)) => unreachable!("an inserting check always returns a reservation"),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(BudgetError::Exhausted(
                "storage unavailable: failing closed".into(),
            )),
        }
    }
}

impl BudgetView for SqlBudget {
    fn verdict(&self, provider: &str, est: &Estimate, ctx: &BudgetCtx) -> BudgetVerdict {
        match self
            .store
            .write(|tx| self.check(tx, provider, est, ctx, false))
        {
            Ok(Ok(_)) => BudgetVerdict::Ok,
            Ok(Err(e)) => e.verdict(),
            Err(_) => BudgetVerdict::Exhausted,
        }
    }

    fn reserve(
        &self,
        provider: &str,
        est: &Estimate,
        ctx: &BudgetCtx,
    ) -> Result<Option<Reservation>, BudgetVerdict> {
        self.try_reserve(provider, est, ctx)
            .map(Some)
            .map_err(|e| e.verdict())
    }

    fn reconcile(&self, r: &Reservation, usage: Option<Usage>, price: Option<&Price>) {
        let now = i(self.clock.now_ms());
        let (micros, estimated, tokens) = match (usage, price) {
            (Some(us), Some(p)) => (p.cost(&us).micros, false, us),
            // No provider-reported usage (or no price): charge what was reserved rather than nothing.
            _ => (r.micros, true, usage.unwrap_or_default()),
        };
        let overrun = micros > r.micros;
        let _ = self.store.write(|tx| {
            let state: Option<String> = tx.query_row("SELECT state FROM reservations WHERE id=?1", [&r.id], |x| x.get(0)).optional()?;
            // A reservation that already expired still gets its usage recorded: the money was spent.
            if !matches!(state.as_deref(), Some("RESERVED" | "EXPIRED")) {
                return Ok(());
            }
            tx.execute(
                "INSERT INTO usage(id, reservation_id, provider, model, agent, task_id, currency, input_tokens, output_tokens, micros, estimated, overrun, price_as_of, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                (jarvis_contracts::new_uuid(), &r.id, &r.provider, &r.model, &r.agent, &r.task_id, &r.currency, i(tokens.input_tokens), i(tokens.output_tokens), i(micros), i64::from(estimated), i64::from(overrun), price.map(|p| p.as_of_unix_ms), now),
            )?;
            tx.execute("UPDATE reservations SET state='RECONCILED', actual_micros=?2 WHERE id=?1", (&r.id, i(micros)))?;
            Ok(())
        });
    }

    fn release(&self, r: &Reservation) {
        let _ = self.store.write(|tx| {
            tx.execute(
                "UPDATE reservations SET state='RELEASED' WHERE id=?1 AND state='RESERVED'",
                [&r.id],
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_windows_are_calendar_correct() {
        // 2026-12-02 11:03:34 UTC
        let t = 1_796_209_414_000u64;
        let (ds, de) = window_range("day", t);
        assert_eq!((ds, de - ds), (1_796_169_600_000, 86_400_000));
        let (ms, me) = window_range("month", t);
        assert_eq!(ms, 1_796_083_200_000, "2026-12-01 00:00 UTC");
        assert_eq!(me - ms, 31 * 86_400_000, "December has 31 days");
        // Leap day: 2024-02-29 12:00 UTC belongs to a 29-day February; the next window starts on March 1st.
        let leap = 1_709_208_000_000u64;
        let (s, e) = window_range("month", leap);
        assert_eq!((e - s) / 86_400_000, 29);
        // Year rollover: 2026-12-31 23:59:59 and 2027-01-01 00:00:00 are in different months.
        assert_ne!(
            window_range("month", 1_798_761_599_000),
            window_range("month", 1_798_761_600_000)
        );
        assert_eq!(window_range("lifetime", 5), (0, i64::MAX));
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));
    }
}

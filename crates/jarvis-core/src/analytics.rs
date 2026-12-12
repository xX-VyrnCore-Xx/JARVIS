//! AI analytics: how many tokens went in and out of the cloud models, by model, by agent and by period, and what
//! the same tokens would have cost at Claude's list prices, so the owner can see what real spending would look
//! like. The count comes from the free-credit ledger (counts only, never text). The prices are a fixed table with
//! a date; they are list prices per million tokens and ignore caching, batch discounts and long-prompt tiers, so
//! the figures are an estimate, not an invoice.

use crate::ai::Tier;
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};

/// When the price table was last checked against Anthropic's published list.
pub const PRICES_AS_OF: &str = "2026-11-03";
const MAX_BUDGET_USD: f64 = 1_000_000.0;
const PROJECTION_DAYS: i64 = 7;
const DAY_MS: i64 = 86_400_000;

/// A Claude model and its list price in USD micros per million tokens.
struct Claude {
    id: &'static str,
    name: &'static str,
    input: u64,
    output: u64,
}

const CLAUDE: [Claude; 5] = [
    Claude {
        id: "claude-fable-5-2",
        name: "Claude Fable 5.2",
        input: 8_000_000,
        output: 40_000_000,
    },
    Claude {
        id: "claude-opus-5-5",
        name: "Claude Opus 5.5",
        input: 4_000_000,
        output: 20_000_000,
    },
    Claude {
        id: "claude-sonnet-5-5",
        name: "Claude Sonnet 5.5",
        input: 2_000_000,
        output: 10_000_000,
    },
    Claude {
        id: "claude-haiku-5-5",
        name: "Claude Haiku 5.5",
        input: 100_000,
        output: 500_000,
    },
    Claude {
        id: "claude-haiku-4-5",
        name: "Claude Haiku 4.5",
        input: 1_000_000,
        output: 5_000_000,
    },
];

/// The Claude model that stands for each of JARVIS's tiers when routed the same way: quick work on Haiku, general
/// work on Sonnet, hard work on Opus.
fn stand_in(t: Tier) -> &'static Claude {
    match t {
        Tier::Fast => &CLAUDE[3],
        Tier::General => &CLAUDE[2],
        Tier::Strong => &CLAUDE[1],
    }
}

/// `tokens x price per million`, rounded up so a small use never shows as free.
fn cost(tokens: u64, per_mtok: u64) -> u64 {
    let v = (u128::from(tokens) * u128::from(per_mtok)).div_ceil(1_000_000);
    u64::try_from(v).unwrap_or(u64::MAX)
}

fn claude_cost(c: &Claude, inp: u64, out: u64) -> u64 {
    cost(inp, c.input).saturating_add(cost(out, c.output))
}

fn u(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

#[derive(Default)]
struct Sum {
    requests: u64,
    input: u64,
    output: u64,
}

struct Row {
    provider: String,
    model: String,
    agent: String,
    requests: u64,
    input: u64,
    output: u64,
}

impl Core {
    fn ledger(&self, from: i64, to: i64) -> Result<Vec<Row>, JarvisError> {
        self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT provider, model, agent, COUNT(*), COALESCE(SUM(input_tokens),0), COALESCE(SUM(output_tokens),0)
                 FROM gw_free_ledger WHERE state = 'RECONCILED' AND at >= ?1 AND at < ?2
                 GROUP BY provider, model, agent ORDER BY provider, agent",
            )?;
            let rows = st
                .query_map((from, to), |r| {
                    Ok(Row {
                        provider: r.get(0)?,
                        model: r.get(1)?,
                        agent: r.get(2)?,
                        requests: u(r.get(3)?),
                        input: u(r.get(4)?),
                        output: u(r.get(5)?),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// One period: totals, the split by model and by agent, the cost at each Claude model, and the cost when each
    /// request is priced at the Claude model that stands for the tier JARVIS actually used.
    fn analytics_window(&self, from: i64, to: i64) -> Result<Value, JarvisError> {
        let rows = self.ledger(from, to)?;
        let mut total = Sum::default();
        let mut by_model: Vec<(String, String, Sum)> = Vec::new();
        let mut by_agent: Vec<(String, Sum)> = Vec::new();
        let mut mixed: u64 = 0;
        for r in &rows {
            total.requests += r.requests;
            total.input += r.input;
            total.output += r.output;
            let tier = Tier::of_entry(&r.provider);
            mixed = mixed.saturating_add(claude_cost(stand_in(tier), r.input, r.output));
            let key = (r.provider.clone(), r.model.clone());
            let i = by_model
                .iter()
                .position(|m| (&m.0, &m.1) == (&key.0, &key.1));
            let m = match i {
                Some(i) => &mut by_model[i].2,
                None => {
                    by_model.push((key.0, key.1, Sum::default()));
                    &mut by_model.last_mut().expect("just pushed").2
                }
            };
            m.requests += r.requests;
            m.input += r.input;
            m.output += r.output;
            let j = by_agent.iter().position(|a| a.0 == r.agent);
            let a = match j {
                Some(j) => &mut by_agent[j].1,
                None => {
                    by_agent.push((r.agent.clone(), Sum::default()));
                    &mut by_agent.last_mut().expect("just pushed").1
                }
            };
            a.requests += r.requests;
            a.input += r.input;
            a.output += r.output;
        }
        Ok(json!({
            "requests": total.requests,
            "input_tokens": total.input,
            "output_tokens": total.output,
            "by_model": by_model.iter().map(|(p, m, s)| json!({
                "provider": p, "model": m, "tier": Tier::of_entry(p).name(),
                "requests": s.requests, "input_tokens": s.input, "output_tokens": s.output,
            })).collect::<Vec<_>>(),
            "by_agent": by_agent.iter().map(|(a, s)| json!({
                "agent": a, "requests": s.requests, "input_tokens": s.input, "output_tokens": s.output,
            })).collect::<Vec<_>>(),
            "claude": CLAUDE.iter().map(|c| json!({
                "id": c.id, "name": c.name, "cost_micros": claude_cost(c, total.input, total.output),
            })).collect::<Vec<_>>(),
            "mixed_cost_micros": mixed,
        }))
    }

    /// The owner's monthly budget in USD micros (0 means none).
    fn ai_budget_micros(&self) -> Result<u64, JarvisError> {
        Ok(u(self.store.read(|c| {
            c.query_row(
                "SELECT monthly_budget_micros FROM analytics_settings WHERE id = 1",
                [],
                |r| r.get::<_, i64>(0),
            )
        })?))
    }

    /// The owner sets or clears (0) the monthly budget they compare the figures with. Their own choice, so it
    /// needs no approval; it limits nothing, it only frames the numbers.
    pub fn ai_set_budget_usd(&self, usd: f64) -> Result<u64, JarvisError> {
        if !usd.is_finite() || !(0.0..=MAX_BUDGET_USD).contains(&usd) {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "the budget is an amount in USD from 0 to 1000000 (0 clears it)",
            ));
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let micros = (usd * 1_000_000.0).round() as i64;
        self.store.write(|tx| {
            tx.execute(
                "UPDATE analytics_settings SET monthly_budget_micros = ?1 WHERE id = 1",
                [micros],
            )
        })?;
        Ok(u(micros))
    }

    /// Everything the Analytics view shows: today, this month and all time, a month-end projection from the last
    /// seven days, and the price table the figures use.
    pub fn ai_analytics(&self) -> Result<Value, JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        let now_u = u64::try_from(now).unwrap_or(0);
        let (d0, d1) = jarvis_gateway::budget::window_range("day", now_u);
        let (m0, m1) = jarvis_gateway::budget::window_range("month", now_u);
        // Projection: the last seven days, spread over the days that actually have data (at least one), x 30.
        let from = now - PROJECTION_DAYS * DAY_MS;
        let recent = self.ledger(from, now + 1)?;
        let first: Option<i64> = self.store.read(|c| {
            c.query_row(
                "SELECT MIN(at) FROM gw_free_ledger WHERE state = 'RECONCILED' AND at >= ?1",
                [from],
                |r| r.get(0),
            )
        })?;
        let basis = first
            .map_or(1, |f| ((now - f).max(0) + DAY_MS - 1) / DAY_MS)
            .clamp(1, PROJECTION_DAYS);
        let (mut inp, mut out, mut mixed) = (0u64, 0u64, 0u64);
        for r in &recent {
            inp = inp.saturating_add(r.input);
            out = out.saturating_add(r.output);
            mixed = mixed.saturating_add(claude_cost(
                stand_in(Tier::of_entry(&r.provider)),
                r.input,
                r.output,
            ));
        }
        let basis_u = u(basis);
        let scale = |v: u64| v.saturating_mul(30).div_ceil(basis_u);
        let (month_in, month_out, month_mixed) = (scale(inp), scale(out), scale(mixed));
        let budget = self.ai_budget_micros()?;
        let pct = |m: u64| {
            if budget == 0 {
                Value::Null
            } else {
                json!(u64::try_from(u128::from(m) * 100 / u128::from(budget)).unwrap_or(u64::MAX))
            }
        };
        Ok(json!({
            "currency": "USD",
            "prices_as_of": PRICES_AS_OF,
            "note": "List prices per million tokens; no caching, batch or long-prompt tiers. An estimate, not an invoice.",
            "prices": CLAUDE.iter().map(|c| json!({
                "id": c.id, "name": c.name,
                "input_micros_per_mtok": c.input, "output_micros_per_mtok": c.output,
            })).collect::<Vec<_>>(),
            "today": self.analytics_window(d0, d1)?,
            "month": self.analytics_window(m0, m1)?,
            "all": self.analytics_window(0, i64::MAX)?,
            "budget_micros": budget,
            "projection": {
                "basis_days": basis,
                "month_input_tokens": month_in,
                "month_output_tokens": month_out,
                "month_micros_mixed": month_mixed,
                "mixed_budget_pct": pct(month_mixed),
                "claude": CLAUDE.iter().map(|c| {
                    let m = claude_cost(c, month_in, month_out);
                    json!({"id": c.id, "name": c.name, "cost_micros": m, "budget_pct": pct(m)})
                }).collect::<Vec<_>>(),
            },
        }))
    }
}

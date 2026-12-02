//! Proactivity runtime (REQ-COGNITIVE-004): persistent schedules and event triggers that start
//! autonomous work, only while the owner's policy switch is on, only inside proactive budgets, and
//! each start leaves a concise decision record. The policy itself is enforced by the core
//! ([`Core::submit_autonomous`] and the task dispatch), not by this scheduler: a scheduler bug cannot
//! start work the policy forbids.
//!
//! A decision record holds a short rationale, the sources and tools used, the stated uncertainty and
//! the cost. There is deliberately no field for the model's reasoning.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_gateway::budget::window_range;
use jarvis_privacy::classify::{Class, Classifier};
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_starts_per_day: u32,
    /// Spend by agent `proactive` allowed per UTC day (micros).
    pub max_cost_micros_per_day: u64,
    /// The month's overall limit and the share of it proactive work may use; interactive use keeps the rest.
    pub monthly_limit_micros: u64,
    pub share_percent: u8,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_starts_per_day: 24,
            max_cost_micros_per_day: 0,
            monthly_limit_micros: 0,
            share_percent: 50,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Skip {
    PolicyOff,
    DailyStartLimit,
    DailyBudget,
    MonthlyShare,
}

impl Skip {
    fn label(&self) -> &'static str {
        match self {
            Self::PolicyOff => "policy_off",
            Self::DailyStartLimit => "daily_start_limit",
            Self::DailyBudget => "daily_budget",
            Self::MonthlyShare => "monthly_share",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    Started { trigger: String, task_id: String },
    Skipped { trigger: String, reason: Skip },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub id: String,
    pub trigger: String,
    pub task_id: Option<String>,
    pub outcome: String,
    pub rationale: String,
    pub sources: Vec<String>,
    pub tools: Vec<String>,
    pub uncertainty: String,
    pub cost_micros: u64,
    pub created_at: i64,
}

/// What a finished piece of proactive work reports about itself.
#[derive(Clone, Debug, Default)]
pub struct Outcome {
    pub sources: Vec<String>,
    pub tools: Vec<String>,
    pub uncertainty: String,
    pub cost_micros: u64,
}

pub struct Proactive {
    core: Arc<Core>,
    limits: Limits,
    classifier: Classifier,
}

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

impl Proactive {
    pub fn new(core: Arc<Core>, limits: Limits) -> Self {
        Self {
            core,
            limits,
            classifier: Classifier::default(),
        }
    }

    fn id_of(
        &self,
        name: &str,
    ) -> Result<(String, String, Option<i64>, String, bool), JarvisError> {
        self.core.store().read(|c| {
            c.query_row(
                "SELECT id, kind, interval_ms, payload, enabled FROM proactive_triggers WHERE name=?1",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? == 1)),
            )
        })
    }

    fn check_payload(&self, name: &str, payload: &str) -> Result<(), JarvisError> {
        if name.is_empty()
            || name.len() > 64
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        {
            return Err(bad(
                "trigger names are 1-64 characters of letters, digits, - _ .",
            ));
        }
        if payload.len() > 4096 || payload.chars().any(char::is_control) {
            return Err(bad(
                "payload must be <= 4096 bytes without control characters",
            ));
        }
        if self.classifier.classify(payload) == Class::Restricted {
            return Err(bad("payload appears to contain secret material"));
        }
        Ok(())
    }

    /// A persistent schedule: first run at `first_run_ms`, then every `interval_ms` (at least 1 s).
    pub fn add_schedule(
        &self,
        name: &str,
        interval_ms: u64,
        first_run_ms: i64,
        payload: &str,
    ) -> Result<String, JarvisError> {
        self.check_payload(name, payload)?;
        if interval_ms < 1_000 {
            return Err(bad("a schedule interval must be at least one second"));
        }
        let id = jarvis_contracts::new_uuid();
        self.core.store().write(|tx| {
            tx.execute(
                "INSERT INTO proactive_triggers(id, name, kind, interval_ms, next_run, payload, created_at) VALUES (?1, ?2, 'schedule', ?3, ?4, ?5, ?6)",
                (&id, name, interval_ms as i64, first_run_ms, payload, jarvis_contracts::now_unix_ms()),
            )
        })?;
        Ok(id)
    }

    pub fn add_event(&self, name: &str, payload: &str) -> Result<String, JarvisError> {
        self.check_payload(name, payload)?;
        let id = jarvis_contracts::new_uuid();
        self.core.store().write(|tx| {
            tx.execute(
                "INSERT INTO proactive_triggers(id, name, kind, payload, created_at) VALUES (?1, ?2, 'event', ?3, ?4)",
                (&id, name, payload, jarvis_contracts::now_unix_ms()),
            )
        })?;
        Ok(id)
    }

    pub fn set_trigger_enabled(&self, name: &str, enabled: bool) -> Result<(), JarvisError> {
        let n = self.core.store().write(|tx| {
            tx.execute(
                "UPDATE proactive_triggers SET enabled=?2 WHERE name=?1",
                (name, i64::from(enabled)),
            )
        })?;
        if n == 0 {
            return Err(bad("unknown trigger"));
        }
        Ok(())
    }

    fn spent(&self, window: &str, now_ms: i64) -> u64 {
        let (a, b) = window_range(window, u64::try_from(now_ms).unwrap_or(0));
        self.core
            .store()
            .read(|c| {
                c.query_row(
                    "SELECT COALESCE(SUM(micros),0) FROM usage WHERE agent='proactive' AND created_at>=?1 AND created_at<?2",
                    (a, b),
                    |r| r.get::<_, i64>(0),
                )
            })
            .map_or(u64::MAX, |v| u64::try_from(v).unwrap_or(0))
    }

    fn starts_today(&self, now_ms: i64) -> u32 {
        let (a, b) = window_range("day", u64::try_from(now_ms).unwrap_or(0));
        self.core
            .store()
            .read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM decisions WHERE outcome='started' AND created_at>=?1 AND created_at<?2",
                    (a, b),
                    |r| r.get::<_, i64>(0),
                )
            })
            .map_or(u32::MAX, |v| u32::try_from(v).unwrap_or(u32::MAX))
    }

    /// Why autonomous work may not start now, if it may not. Interactive work never asks.
    pub fn admit(&self, now_ms: i64) -> Result<(), Skip> {
        if !self.core.proactive_enabled() {
            return Err(Skip::PolicyOff);
        }
        if self.starts_today(now_ms) >= self.limits.max_starts_per_day {
            return Err(Skip::DailyStartLimit);
        }
        if self.spent("day", now_ms) >= self.limits.max_cost_micros_per_day {
            return Err(Skip::DailyBudget);
        }
        let share = u128::from(self.limits.monthly_limit_micros)
            * u128::from(self.limits.share_percent.min(100))
            / 100;
        if u128::from(self.spent("month", now_ms)) >= share {
            return Err(Skip::MonthlyShare);
        }
        Ok(())
    }

    fn record(
        &self,
        trigger_id: &str,
        task_id: Option<&str>,
        outcome: &str,
        rationale: &str,
        now_ms: i64,
    ) -> Result<(), JarvisError> {
        self.core.store().write(|tx| {
            tx.execute(
                "INSERT INTO decisions(id, trigger_id, task_id, outcome, rationale, sources, tools, uncertainty, created_at) VALUES (?1, ?2, ?3, ?4, ?5, '[]', '[]', 'not assessed', ?6)",
                (jarvis_contracts::new_uuid(), trigger_id, task_id, outcome, rationale, now_ms),
            )
            .map(|_| ())
        })
    }

    fn launch(&self, name: &str, now_ms: i64, key_suffix: &str) -> Result<Launch, JarvisError> {
        let (id, kind, _, payload, enabled) = self.id_of(name)?;
        if !enabled {
            return Err(bad("trigger is disabled"));
        }
        let last: String = self.core.store().read(|c| {
            c.query_row(
                "SELECT last_status FROM proactive_triggers WHERE id=?1",
                [&id],
                |r| r.get(0),
            )
        })?;
        let status = |s: &str| {
            self.core.store().write(|tx| {
                tx.execute(
                    "UPDATE proactive_triggers SET last_status=?2 WHERE id=?1",
                    (&id, s),
                )
            })
        };
        if let Err(reason) = self.admit(now_ms) {
            let label = format!("skipped:{}", reason.label());
            if last != label {
                // One record per change of reason, not one per tick.
                status(&label)?;
                self.record(
                    &id,
                    None,
                    &label,
                    &format!(
                        "{kind} trigger '{name}' was due but not started: {}",
                        reason.label()
                    ),
                    now_ms,
                )?;
            }
            return Ok(Launch::Skipped {
                trigger: name.into(),
                reason,
            });
        }
        match self.core.submit_autonomous(
            &payload,
            &format!("proactive:{id}:{key_suffix}"),
            600_000,
        ) {
            Ok(task_id) => {
                status("started")?;
                self.record(
                    &id,
                    Some(&task_id),
                    "started",
                    &format!("{kind} trigger '{name}' started a background task"),
                    now_ms,
                )?;
                Ok(Launch::Started {
                    trigger: name.into(),
                    task_id,
                })
            }
            Err(e) if e.code == ErrorCode::PermissionDenied => Ok(Launch::Skipped {
                trigger: name.into(),
                reason: Skip::PolicyOff,
            }),
            Err(e) => Err(e),
        }
    }

    /// Start every schedule that is due. A schedule that was missed (the program was off) runs once,
    /// not once per missed interval, and its next run is claimed *before* it starts: if the program
    /// dies in between, that run is lost rather than repeated.
    pub fn tick(&self, now_ms: i64) -> Result<Vec<Launch>, JarvisError> {
        let due: Vec<(String, String, i64, i64)> = self.core.store().read(|c| {
            c.prepare("SELECT name, id, interval_ms, next_run FROM proactive_triggers WHERE kind='schedule' AND enabled=1 AND next_run<=?1 ORDER BY next_run, name")?
                .query_map([now_ms], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
        })?;
        let mut out = vec![];
        for (name, id, interval, due_at) in due {
            self.core.store().write(|tx| {
                tx.execute(
                    "UPDATE proactive_triggers SET next_run=?2 WHERE id=?1",
                    (&id, now_ms + interval),
                )
            })?;
            out.push(self.launch(&name, now_ms, &due_at.to_string())?);
        }
        Ok(out)
    }

    pub fn fire_event(&self, name: &str, now_ms: i64) -> Result<Launch, JarvisError> {
        let (_, kind, ..) = self.id_of(name)?;
        if kind != "event" {
            return Err(bad("not an event trigger"));
        }
        self.launch(name, now_ms, &jarvis_contracts::new_uuid())
    }

    /// Attach what the work reports about itself to its decision record. Text is length-limited
    /// and refused if it contains secret material; there is no place for reasoning traces.
    pub fn complete(&self, task_id: &str, o: &Outcome) -> Result<(), JarvisError> {
        let fields: Vec<&str> = o
            .sources
            .iter()
            .chain(&o.tools)
            .map(String::as_str)
            .chain([o.uncertainty.as_str()])
            .collect();
        if o.sources.len() > 16
            || o.tools.len() > 16
            || fields
                .iter()
                .any(|f| f.len() > 300 || f.chars().any(char::is_control))
            || fields
                .iter()
                .any(|f| self.classifier.classify(f) == Class::Restricted)
        {
            return Err(bad(
                "decision details are too long or contain restricted content",
            ));
        }
        let sources = serde_json_list(&o.sources);
        let tools = serde_json_list(&o.tools);
        let n = self.core.store().write(|tx| {
            tx.execute(
                "UPDATE decisions SET sources=?2, tools=?3, uncertainty=?4, cost_micros=?5 WHERE task_id=?1 AND outcome='started'",
                (task_id, &sources, &tools, if o.uncertainty.is_empty() { "not assessed" } else { &o.uncertainty }, o.cost_micros as i64),
            )
        })?;
        if n == 0 {
            return Err(bad("no decision record for this task"));
        }
        Ok(())
    }

    pub fn decisions(&self, limit: usize) -> Result<Vec<Decision>, JarvisError> {
        self.core.store().read(|c| {
            c.prepare("SELECT d.id, COALESCE(t.name, ''), d.task_id, d.outcome, d.rationale, d.sources, d.tools, d.uncertainty, d.cost_micros, d.created_at FROM decisions d LEFT JOIN proactive_triggers t ON t.id = d.trigger_id ORDER BY d.created_at DESC, d.rowid DESC LIMIT ?1")?
                .query_map([limit as i64], |r| {
                    Ok(Decision {
                        id: r.get(0)?,
                        trigger: r.get(1)?,
                        task_id: r.get(2)?,
                        outcome: r.get(3)?,
                        rationale: r.get(4)?,
                        sources: parse_list(&r.get::<_, String>(5)?),
                        tools: parse_list(&r.get::<_, String>(6)?),
                        uncertainty: r.get(7)?,
                        cost_micros: u64::try_from(r.get::<_, i64>(8)?).unwrap_or(0),
                        created_at: r.get(9)?,
                    })
                })?
                .collect()
        })
    }
}

fn serde_json_list(v: &[String]) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "[]".into())
}

fn parse_list(s: &str) -> Vec<String> {
    serde_json::from_str(s).unwrap_or_default()
}

//! Routing (REQ-AI-GATEWAY-002): filter by policy, privacy, capability, availability and budget
//! before scoring quality, cost and latency. Every candidate is kept with its reason, so a selection
//! is always explainable. A user override can narrow the choice but never bypass a filter.

use crate::registry::{Availability, ConfidentialMode, Kind, Registry};
use crate::types::{Estimate, GenRequest, Price, Usage};
use jarvis_privacy::{Class, Classifier};
use std::collections::HashSet;
use std::fmt;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BudgetVerdict {
    Ok,
    Exhausted,
    UnknownPrice,
}

/// Who is asking, for per-agent, per-task and per-model budgets.
#[derive(Clone, Debug, Default)]
pub struct BudgetCtx {
    pub agent: String,
    pub task_id: String,
    pub model: String,
}

/// Money set aside for one call. It must be reconciled or released exactly once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reservation {
    pub id: String,
    pub micros: u64,
    pub currency: String,
    pub provider: String,
    pub model: String,
    pub agent: String,
    pub task_id: String,
}

/// What the router and the gateway need from budget accounting. `verdict` is a read-only check used
/// for routing; `reserve` is the authoritative atomic claim made right before a call.
pub trait BudgetView: Send + Sync {
    fn verdict(&self, provider: &str, est: &Estimate, ctx: &BudgetCtx) -> BudgetVerdict;

    /// Atomically claim the worst-case cost. `Ok(None)` means this budget does not meter reservations.
    fn reserve(
        &self,
        _provider: &str,
        _est: &Estimate,
        _ctx: &BudgetCtx,
    ) -> Result<Option<Reservation>, BudgetVerdict> {
        Ok(None)
    }

    /// Settle with the provider-reported usage; without usage the reserved amount is charged.
    fn reconcile(&self, _r: &Reservation, _usage: Option<Usage>, _price: Option<&Price>) {}

    /// The call produced nothing: give the reservation back.
    fn release(&self, _r: &Reservation) {}
}

/// Simple budget for tests that do not need accounting: exhausted providers and owner-capped providers.
#[derive(Default)]
pub struct StaticBudget {
    pub exhausted: Mutex<HashSet<String>>,
    /// Providers that may be used even without a verified price because the owner set a cap.
    pub capped: HashSet<String>,
}

impl BudgetView for StaticBudget {
    fn verdict(&self, provider: &str, est: &Estimate, _ctx: &BudgetCtx) -> BudgetVerdict {
        if self
            .exhausted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(provider)
        {
            BudgetVerdict::Exhausted
        } else if est.max_cost.is_none() && !self.capped.contains(provider) {
            BudgetVerdict::UnknownPrice
        } else {
            BudgetVerdict::Ok
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reject {
    Disabled,
    CloudOff,
    NotOverride,
    NotConfigured,
    PrivacyRestricted,
    PrivacyConfidential,
    MissingModality,
    NoTools,
    ContextTooSmall,
    CircuitOpen,
    QuotaExhausted,
    Unhealthy,
    BudgetExhausted,
    UnknownPrice,
}

impl Reject {
    /// Rejected by policy (as opposed to being temporarily unavailable).
    pub fn is_policy(self) -> bool {
        matches!(
            self,
            Self::Disabled
                | Self::CloudOff
                | Self::PrivacyRestricted
                | Self::PrivacyConfidential
                | Self::BudgetExhausted
                | Self::UnknownPrice
        )
    }
}

impl fmt::Display for Reject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Weights {
    pub quality: f64,
    pub cost: f64,
    pub latency: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            quality: 0.6,
            cost: 0.25,
            latency: 0.15,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Candidate {
    pub id: String,
    pub verdict: Result<f64, Reject>,
}

#[derive(Clone, Debug)]
pub struct Decision {
    /// Accepted candidates best first, then rejected ones by id.
    pub candidates: Vec<Candidate>,
    /// Most sensitive class found in the request.
    pub class: Class,
    pub override_requested: Option<String>,
}

impl Decision {
    pub fn ranked(&self) -> Vec<&str> {
        self.candidates
            .iter()
            .filter(|c| c.verdict.is_ok())
            .map(|c| c.id.as_str())
            .collect()
    }

    pub fn rejection(&self, id: &str) -> Option<Reject> {
        self.candidates
            .iter()
            .find(|c| c.id == id)
            .and_then(|c| c.verdict.err())
    }

    /// One log line: no prompt content, only providers, scores and reasons.
    pub fn summary(&self) -> String {
        let parts: Vec<String> = self
            .candidates
            .iter()
            .map(|c| match c.verdict {
                Ok(s) => format!("{}=ok({s:.3})", c.id),
                Err(r) => format!("{}=rejected({r})", c.id),
            })
            .collect();
        format!(
            "class={} candidates=[{}]",
            self.class.as_str(),
            parts.join(" ")
        )
    }
}

pub struct RouteInput<'a> {
    pub req: &'a GenRequest,
    pub classifier: &'a Classifier,
    pub budget: &'a dyn BudgetView,
    pub agent: &'a str,
    pub task_id: &'a str,
    pub override_provider: Option<&'a str>,
    pub cloud_enabled: bool,
    pub now: u64,
}

pub fn decide(reg: &Registry, w: &Weights, inp: &RouteInput<'_>) -> Decision {
    let req = inp.req;
    let c = inp.classifier;
    let current = c.classify(req.current());
    let system = c.classify(&req.system());
    // History that is restricted is withheld from cloud requests, so it does not block them.
    let history_conf = req
        .history()
        .iter()
        .map(|m| c.classify(&m.text))
        .filter(|k| *k == Class::Confidential)
        .max();
    let cloud_class = current
        .max(system)
        .max(history_conf.unwrap_or(Class::Internal));
    let all_class = req
        .messages
        .iter()
        .map(|m| c.classify(&m.text))
        .max()
        .unwrap_or(Class::Internal);
    let need_tokens = req.estimated_input_tokens() + u64::from(req.max_output_tokens);

    let mut accepted: Vec<(String, f64, f64, f64)> = Vec::new(); // id, quality, cost, latency
    let mut rejected: Vec<Candidate> = Vec::new();
    for e in reg.entries() {
        let info = &e.info;
        let reject = (|| {
            if !info.enabled {
                return Some(Reject::Disabled);
            }
            if info.kind == Kind::Cloud && !inp.cloud_enabled {
                return Some(Reject::CloudOff);
            }
            if inp.override_provider.is_some_and(|o| o != info.id) {
                return Some(Reject::NotOverride);
            }
            if !e.adapter.is_configured() {
                return Some(Reject::NotConfigured);
            }
            if info.kind == Kind::Cloud {
                if current == Class::Restricted || system == Class::Restricted {
                    return Some(Reject::PrivacyRestricted);
                }
                if cloud_class == Class::Confidential && info.confidential == ConfidentialMode::Deny
                {
                    return Some(Reject::PrivacyConfidential);
                }
            }
            if !req.needs.modalities.is_subset(&info.cap.modalities) {
                return Some(Reject::MissingModality);
            }
            if req.needs.tools && !info.cap.tools {
                return Some(Reject::NoTools);
            }
            if req.needs.min_context_tokens > info.cap.context_tokens
                || need_tokens > u64::from(info.cap.context_tokens)
            {
                return Some(Reject::ContextTooSmall);
            }
            match reg.availability(&info.id, inp.now) {
                Availability::Available => {}
                Availability::CircuitOpen => return Some(Reject::CircuitOpen),
                Availability::QuotaExhausted => return Some(Reject::QuotaExhausted),
                Availability::Unhealthy => return Some(Reject::Unhealthy),
            }
            if info.kind == Kind::Cloud {
                match inp.budget.verdict(
                    &info.id,
                    &e.adapter.estimate(req),
                    &BudgetCtx {
                        agent: inp.agent.to_string(),
                        task_id: inp.task_id.to_string(),
                        model: e.adapter.model(),
                    },
                ) {
                    BudgetVerdict::Ok => {}
                    BudgetVerdict::Exhausted => return Some(Reject::BudgetExhausted),
                    BudgetVerdict::UnknownPrice => return Some(Reject::UnknownPrice),
                }
            }
            None
        })();
        match reject {
            Some(r) => rejected.push(Candidate {
                id: info.id.clone(),
                verdict: Err(r),
            }),
            None => {
                let cost = e
                    .adapter
                    .estimate(req)
                    .max_cost
                    .map_or(0.0, |m| m.micros as f64);
                accepted.push((
                    info.id.clone(),
                    info.eval_score,
                    cost,
                    reg.latency_ms(&info.id) as f64,
                ));
            }
        }
    }
    let max_cost = accepted.iter().map(|a| a.2).fold(0.0, f64::max);
    let max_lat = accepted.iter().map(|a| a.3).fold(0.0, f64::max);
    let mut scored: Vec<Candidate> = accepted
        .into_iter()
        .map(|(id, q, cost, lat)| {
            let cn = if max_cost > 0.0 { cost / max_cost } else { 0.0 };
            let ln = if max_lat > 0.0 { lat / max_lat } else { 0.0 };
            Candidate {
                id,
                verdict: Ok(w.quality * q - w.cost * cn - w.latency * ln),
            }
        })
        .collect();
    scored.sort_by(|a, b| {
        b.verdict
            .unwrap_or(f64::MIN)
            .total_cmp(&a.verdict.unwrap_or(f64::MIN))
            .then_with(|| a.id.cmp(&b.id))
    });
    rejected.sort_by(|a, b| a.id.cmp(&b.id));
    scored.extend(rejected);
    Decision {
        candidates: scored,
        class: all_class,
        override_requested: inp.override_provider.map(str::to_string),
    }
}

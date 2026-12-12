//! Provider registry: static facts (capabilities, price, evaluation score, privacy policy) from a
//! validated config, plus runtime health (circuit breaker, latency, quota exhaustion).

/// A cloud model may think for a while before it sends its first byte; the conversation's own deadline is 60 s.
const CLOUD_TIMEOUT_MS: u64 = 55_000;

use crate::adapter::{Adapter, Capability, CloudAdapter, ErrKind, HealthState, MockLocalAdapter};
use crate::breaker::{Breaker, BreakerCfg};
use crate::codec::Api;
use crate::transport::Transport;
use crate::types::{Modality, Price};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::keystore::KeyStore;
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Local,
    Cloud,
}

/// Provider-specific policy for confidential (not restricted) data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfidentialMode {
    /// Confidential content never goes to this provider.
    Deny,
    /// Confidential fields are redacted before sending.
    Redact,
}

#[derive(Clone, Debug)]
pub struct ProviderInfo {
    pub id: String,
    pub kind: Kind,
    pub enabled: bool,
    pub cap: Capability,
    pub price: Option<Price>,
    /// Measured quality in 0..=1 (from the evaluation suite; a configured prior until measured).
    pub eval_score: f64,
    pub latency_ms: u64,
    pub confidential: ConfidentialMode,
}

pub struct Entry {
    pub info: ProviderInfo,
    pub adapter: Arc<dyn Adapter>,
}

struct Runtime {
    breaker: Breaker,
    latency_ema_ms: f64,
    exhausted_until_ms: u64,
}

pub struct Registry {
    entries: Vec<Entry>,
    runtime: Mutex<HashMap<String, Runtime>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Available,
    CircuitOpen,
    QuotaExhausted,
    Unhealthy,
}

impl Registry {
    pub fn new(entries: Vec<Entry>, breaker: BreakerCfg) -> Self {
        let runtime = entries
            .iter()
            .map(|e| {
                (
                    e.info.id.clone(),
                    Runtime {
                        breaker: Breaker::new(breaker),
                        latency_ema_ms: e.info.latency_ms as f64,
                        exhausted_until_ms: 0,
                    },
                )
            })
            .collect();
        Self {
            entries,
            runtime: Mutex::new(runtime),
        }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.info.id == id)
    }

    fn with<T>(&self, id: &str, f: impl FnOnce(&mut Runtime) -> T) -> Option<T> {
        self.runtime
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_mut(id)
            .map(f)
    }

    pub fn availability(&self, id: &str, now: u64) -> Availability {
        let adapter_unhealthy = self
            .get(id)
            .is_some_and(|e| e.adapter.health() == HealthState::Unhealthy);
        self.with(id, |r| {
            if r.exhausted_until_ms > now {
                Availability::QuotaExhausted
            } else if !r.breaker.peek(now) {
                Availability::CircuitOpen
            } else if adapter_unhealthy {
                Availability::Unhealthy
            } else {
                Availability::Available
            }
        })
        .unwrap_or(Availability::Unhealthy)
    }

    /// Begin a call through the breaker (a half-open circuit lets exactly one trial through).
    pub fn allow(&self, id: &str, now: u64) -> bool {
        self.with(id, |r| r.exhausted_until_ms <= now && r.breaker.allow(now))
            .unwrap_or(false)
    }

    pub fn record_success(&self, id: &str, latency_ms: u64) {
        self.with(id, |r| {
            r.breaker.record_success();
            r.latency_ema_ms = 0.7 * r.latency_ema_ms + 0.3 * latency_ms as f64;
        });
    }

    pub fn record_failure(&self, id: &str, kind: ErrKind, now: u64) {
        self.with(id, |r| {
            if kind == ErrKind::Auth {
                r.breaker.trip(now)
            } else {
                r.breaker.record_failure(now)
            }
        });
    }

    pub fn mark_exhausted(&self, id: &str, until_ms: u64) {
        self.with(id, |r| r.exhausted_until_ms = until_ms);
    }

    pub fn latency_ms(&self, id: &str) -> u64 {
        self.with(id, |r| r.latency_ema_ms.round() as u64)
            .unwrap_or(u64::MAX)
    }

    pub fn breaker_state(&self, id: &str) -> &'static str {
        self.with(id, |r| r.breaker.name()).unwrap_or("unknown")
    }
}

// ---- configuration ----

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceCfg {
    pub input_micros_per_mtok: u64,
    pub output_micros_per_mtok: u64,
    pub currency: String,
    pub as_of_unix_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderCfg {
    pub id: String,
    pub kind: String,
    pub api: Option<String>,
    pub base_url: Option<String>,
    pub model: Option<String>,
    /// Another entry of the same host whose key this entry uses (several models, one key).
    pub key_from: Option<String>,
    pub enabled: bool,
    pub modalities: Vec<String>,
    pub tools: bool,
    pub context_tokens: u32,
    pub eval_score: f64,
    pub latency_ms: u64,
    pub confidential: Option<String>,
    pub timeout_ms: Option<u64>,
    pub price: Option<PriceCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvidersConfig {
    pub provider: Vec<ProviderCfg>,
}

fn bad(msg: impl Into<String>) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, msg)
}

pub fn load_config(text: &str) -> Result<ProvidersConfig, JarvisError> {
    let cfg: ProvidersConfig =
        toml::from_str(text).map_err(|e| bad(format!("providers config: {e}")))?;
    let mut seen = HashSet::new();
    for p in &cfg.provider {
        let id_ok = !p.id.is_empty()
            && p.id.len() <= 40
            && p.id
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if !id_ok || !seen.insert(p.id.clone()) {
            return Err(bad(format!(
                "provider id '{}' is invalid or duplicated",
                p.id
            )));
        }
        if !(0.0..=1.0).contains(&p.eval_score) || p.context_tokens == 0 {
            return Err(bad(format!(
                "{}: eval_score must be in 0..=1 and context_tokens positive",
                p.id
            )));
        }
        if p.modalities.is_empty() || p.modalities.iter().any(|m| parse_modality(m).is_none()) {
            return Err(bad(format!("{}: unknown or missing modality", p.id)));
        }
        match p.kind.as_str() {
            "local" => {
                if p.price.is_some() || p.base_url.is_some() {
                    return Err(bad(format!(
                        "{}: local providers have no price or URL",
                        p.id
                    )));
                }
            }
            "cloud" => {
                let url_ok = p
                    .base_url
                    .as_deref()
                    .is_some_and(|u| u.starts_with("https://"));
                if !url_ok || p.api.as_deref().and_then(Api::parse).is_none() {
                    return Err(bad(format!(
                        "{}: cloud providers need an https base_url and a known api",
                        p.id
                    )));
                }
                if p.price.as_ref().is_some_and(|x| x.currency.is_empty()) {
                    return Err(bad(format!("{}: price needs a currency", p.id)));
                }
            }
            _ => return Err(bad(format!("{}: kind must be local or cloud", p.id))),
        }
        if let Some(from) = p.key_from.as_deref() {
            // A key is only ever shared inside one host and one api, so it can never reach another service.
            let ok = from != p.id
                && p.kind == "cloud"
                && cfg.provider.iter().any(|q| {
                    q.id == from
                        && q.key_from.is_none()
                        && q.kind == "cloud"
                        && q.base_url == p.base_url
                        && q.api == p.api
                });
            if !ok {
                return Err(bad(format!(
                    "{}: key_from must name another cloud entry with the same base_url and api",
                    p.id
                )));
            }
        }
        if p.confidential
            .as_deref()
            .is_some_and(|c| c != "deny" && c != "redact")
        {
            return Err(bad(format!(
                "{}: confidential must be deny or redact",
                p.id
            )));
        }
    }
    Ok(cfg)
}

fn parse_modality(s: &str) -> Option<Modality> {
    match s {
        "text" => Some(Modality::Text),
        "image" => Some(Modality::Image),
        "audio" => Some(Modality::Audio),
        _ => None,
    }
}

/// Build adapters from a validated config. Cloud providers use `transport` and read credentials from `keys`.
pub fn build_registry(
    cfg: &ProvidersConfig,
    transport: Arc<dyn Transport>,
    keys: Arc<dyn KeyStore>,
    breaker: BreakerCfg,
) -> Registry {
    let entries = cfg
        .provider
        .iter()
        .map(|p| {
            let cap = Capability {
                modalities: p
                    .modalities
                    .iter()
                    .filter_map(|m| parse_modality(m))
                    .collect::<BTreeSet<_>>(),
                tools: p.tools,
                context_tokens: p.context_tokens,
            };
            let price = p.price.as_ref().map(|x| Price {
                input_micros_per_mtok: x.input_micros_per_mtok,
                output_micros_per_mtok: x.output_micros_per_mtok,
                currency: x.currency.clone(),
                as_of_unix_ms: x.as_of_unix_ms,
            });
            let kind = if p.kind == "cloud" {
                Kind::Cloud
            } else {
                Kind::Local
            };
            let adapter: Arc<dyn Adapter> = match kind {
                Kind::Local => Arc::new(MockLocalAdapter::new(&p.id, cap.clone())),
                Kind::Cloud => Arc::new(
                    CloudAdapter::new(
                        &p.id,
                        p.api.as_deref().and_then(Api::parse).unwrap_or(Api::OpenAi),
                        p.base_url.as_deref().unwrap_or(""),
                        p.model.as_deref().unwrap_or(""),
                        cap.clone(),
                        price.clone(),
                        p.timeout_ms.unwrap_or(CLOUD_TIMEOUT_MS),
                        transport.clone(),
                        keys.clone(),
                    )
                    .with_key_from(p.key_from.as_deref()),
                ),
            };
            let confidential = if p.confidential.as_deref() == Some("redact") {
                ConfidentialMode::Redact
            } else {
                ConfidentialMode::Deny
            };
            Entry {
                info: ProviderInfo {
                    id: p.id.clone(),
                    kind,
                    enabled: p.enabled,
                    cap,
                    price,
                    eval_score: p.eval_score,
                    latency_ms: p.latency_ms,
                    confidential,
                },
                adapter,
            }
        })
        .collect();
    Registry::new(entries, breaker)
}

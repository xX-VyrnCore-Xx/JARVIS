//! The self-model (REQ-COGNITIVE-003): what the system can do right now, its limits, resources,
//! performance and current goals, built from live state so that disabling something changes it. It is
//! a status report, not a claim of awareness. Only capabilities and limits reach a prompt; resources,
//! performance and goals stay local.

use crate::registry::{Availability, Kind, Registry};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Enabled,
    /// Turned off by the owner or by configuration.
    Disabled,
    /// Should work but cannot right now (circuit open, quota, unhealthy).
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityState {
    pub name: String,
    pub state: State,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct SelfModel {
    pub capabilities: Vec<CapabilityState>,
    pub limits: Vec<String>,
    pub resources: BTreeMap<String, String>,
    pub performance: BTreeMap<String, String>,
    pub goals: Vec<String>,
}

/// What the registry cannot know by itself.
#[derive(Clone, Debug, Default)]
pub struct Inputs {
    pub cloud_enabled: bool,
    pub proactive_enabled: bool,
    pub goals: Vec<String>,
    pub resources: BTreeMap<String, String>,
}

impl SelfModel {
    pub fn capture(reg: &Registry, now_ms: u64, i: &Inputs) -> Self {
        let mut m = Self::default();
        let (mut local_ok, mut cloud_ok) = (false, false);
        let (mut ctx_max, mut local_off, mut cloud_off) = (0u32, 0, 0);
        for e in reg.entries() {
            let (state, reason) = if !e.info.enabled {
                (State::Disabled, "disabled in configuration".to_string())
            } else if !e.adapter.is_configured() {
                (State::Disabled, "not configured".to_string())
            } else if e.info.kind == Kind::Cloud && !i.cloud_enabled {
                (State::Disabled, "cloud use is off".to_string())
            } else {
                match reg.availability(&e.info.id, now_ms) {
                    Availability::Available => (State::Enabled, String::new()),
                    other => (State::Unavailable, format!("{other:?}")),
                }
            };
            let ok = state == State::Enabled;
            match e.info.kind {
                Kind::Local => {
                    local_ok |= ok;
                    local_off += usize::from(!ok);
                }
                Kind::Cloud => {
                    cloud_ok |= ok;
                    cloud_off += usize::from(!ok);
                }
            }
            if ok {
                ctx_max = ctx_max.max(e.info.cap.context_tokens);
            }
            m.performance.insert(
                format!("latency_ms:{}", e.info.id),
                reg.latency_ms(&e.info.id).to_string(),
            );
            m.capabilities.push(CapabilityState {
                name: format!("provider:{}", e.info.id),
                state,
                reason,
            });
        }
        let summary = |name: &str, ok: bool, off: usize| CapabilityState {
            name: name.into(),
            state: if ok {
                State::Enabled
            } else {
                State::Unavailable
            },
            reason: if ok {
                String::new()
            } else {
                format!("{off} provider(s) off or down")
            },
        };
        m.capabilities
            .push(summary("local generation", local_ok, local_off));
        m.capabilities.push(CapabilityState {
            name: "cloud generation".into(),
            state: if !i.cloud_enabled {
                State::Disabled
            } else if cloud_ok {
                State::Enabled
            } else {
                State::Unavailable
            },
            reason: if i.cloud_enabled {
                String::new()
            } else {
                "cloud use is off".into()
            },
        });
        m.capabilities.push(CapabilityState {
            name: "proactivity".into(),
            state: if i.proactive_enabled {
                State::Enabled
            } else {
                State::Disabled
            },
            reason: if i.proactive_enabled {
                String::new()
            } else {
                "proactive policy is off".into()
            },
        });
        let _ = cloud_off;
        m.limits
            .push(format!("largest context available: {ctx_max} tokens"));
        m.limits
            .push("cannot act outside what the core authorizes".into());
        m.resources = i.resources.clone();
        m.goals = i.goals.clone();
        m
    }

    pub fn state_of(&self, name: &str) -> Option<State> {
        self.capabilities
            .iter()
            .find(|c| c.name == name)
            .map(|c| c.state)
    }

    /// Prompt text: categories and limits only. Provider ids, resources, performance and goals are not included.
    pub fn describe_for_prompt(&self) -> String {
        let mut out = String::from("Current capabilities:");
        for c in self
            .capabilities
            .iter()
            .filter(|c| !c.name.starts_with("provider:"))
        {
            let s = match c.state {
                State::Enabled => "available",
                State::Disabled => "OFF (do not offer or imply it)",
                State::Unavailable => "temporarily unavailable",
            };
            out += &format!("\n- {}: {s}", c.name);
        }
        for l in &self.limits {
            out += &format!("\n- limit: {l}");
        }
        out
    }

    pub fn save(&self, store: &Store) -> Result<i64, JarvisError> {
        let body = serde_json::to_string(self).map_err(|_| {
            JarvisError::new(ErrorCode::InvalidArgument, "self-model not serializable")
        })?;
        store.write(|tx| {
            tx.execute(
                "INSERT INTO self_model(body, created_at) VALUES (?1, ?2)",
                (&body, jarvis_contracts::now_unix_ms()),
            )?;
            Ok(tx.last_insert_rowid())
        })
    }

    pub fn latest(store: &Store) -> Result<Option<Self>, JarvisError> {
        let b: Option<String> = store.read(|c| {
            match c.query_row(
                "SELECT body FROM self_model ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            ) {
                Ok(b) => Ok(Some(b)),
                Err(jarvis_store::rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(e),
            }
        })?;
        b.map(|b| {
            serde_json::from_str(&b).map_err(|_| {
                JarvisError::new(ErrorCode::InvalidArgument, "stored self-model is damaged")
            })
        })
        .transpose()
    }
}

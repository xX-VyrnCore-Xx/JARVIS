//! Actions the core performs itself once the owner approves them (M10): adding a paired device and
//! creating a temporary agent. A request only puts the exact action in front of the owner through
//! the existing approval (single use, expiry, bound to the action hash); nothing is created or
//! approved until the owner says yes, and the core checks every limit again when it acts, so what
//! runs is what was shown. Revoking a device and retiring an agent only reduce access, so they need
//! no approval. A created agent holds permissions only: it runs nothing, because no agent is
//! connected to the task runner, and a paired device receives nothing, because sync is not connected.

use crate::approvals::{request_core, Ask};
use crate::Core;
use jarvis_agents::{Agents, Manifest, Policy};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_devices::Devices;
use jarvis_security::approval::Pending;
use jarvis_security::policy::Risk;
use serde_json::{json, Value};
use std::collections::BTreeSet;

pub(crate) const TOOL_DEVICE: &str = "core.device.approve";
pub(crate) const TOOL_AGENT: &str = "core.agent.create";
pub(crate) const TOOL_WAKE: &str = "core.voice.wake";
pub(crate) const TOOL_MODEL: &str = "core.models.install";
/// What a paired device may be allowed to do. Nothing else can be granted.
const DEVICE_CAPS: [&str; 2] = ["notify", "sync"];
const MAX_DEVICE_DAYS: i64 = 30;
const MAX_AGENT_HOURS: i64 = 24;
const DAY_MS: i64 = 86_400_000;
const HOUR_MS: i64 = 3_600_000;
const OWNER: &str = "owner";

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn clean_name(name: &str) -> Result<String, JarvisError> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 80 || n.chars().any(char::is_control) {
        return Err(invalid("a device name is 1 to 80 plain characters"));
    }
    Ok(n.to_string())
}

fn device_caps(caps: &[String]) -> Result<Vec<String>, JarvisError> {
    let set: BTreeSet<&str> = caps.iter().map(String::as_str).collect();
    if set.iter().any(|c| !DEVICE_CAPS.contains(c)) {
        return Err(invalid("a device may be allowed to: notify, sync"));
    }
    Ok(set.into_iter().map(str::to_string).collect())
}

fn agent_policy() -> Policy {
    Policy::up_to(Risk::R1)
}

/// The tools a profile may give an agent now: the profile's tools inside the policy.
fn profile_tools(profile: &str) -> Result<Vec<String>, JarvisError> {
    let p = jarvis_agents::profiles()
        .into_iter()
        .find(|p| p.name == profile)
        .ok_or_else(|| invalid("unknown agent profile"))?;
    let allowed = agent_policy().allowed_tools;
    let tools: Vec<String> = p
        .tools
        .iter()
        .filter(|t| allowed.contains(**t))
        .map(|t| (*t).to_string())
        .collect();
    if tools.is_empty() {
        return Err(JarvisError::new(
            ErrorCode::PermissionDenied,
            "the policy gives this profile no tool",
        ));
    }
    Ok(tools)
}

fn hours_ok(hours: i64) -> Result<i64, JarvisError> {
    if (1..=MAX_AGENT_HOURS).contains(&hours) {
        Ok(hours)
    } else {
        Err(invalid("an agent lives 1 to 24 hours"))
    }
}

fn days_ok(days: i64) -> Result<i64, JarvisError> {
    if (1..=MAX_DEVICE_DAYS).contains(&days) {
        Ok(days)
    } else {
        Err(invalid("a device approval lasts 1 to 30 days"))
    }
}

impl Core {
    pub(crate) fn ask_core(
        &self,
        tool: &str,
        target: &str,
        summary: &str,
    ) -> Result<String, JarvisError> {
        request_core(
            &self.store,
            self.notifier.as_ref(),
            &|t| self.is_restricted(t),
            &Ask {
                actor: OWNER,
                tool,
                target,
                risk: "R2",
                summary,
                task_id: None,
            },
        )
    }

    /// A device asks to be paired. It is stored as pending (it can do nothing) and the owner is asked.
    pub fn device_request(
        &self,
        name: &str,
        public_key: &str,
        caps: &[String],
        days: i64,
    ) -> Result<Value, JarvisError> {
        self.admit()?;
        let (name, caps, days) = (clean_name(name)?, device_caps(caps)?, days_ok(days)?);
        let refs: Vec<&str> = caps.iter().map(String::as_str).collect();
        let id = Devices::new(&self.store).request_pairing(
            &name,
            public_key,
            &refs,
            jarvis_contracts::now_unix_ms(),
        )?;
        let target =
            json!({"device": id, "name": name, "capabilities": caps, "days": days}).to_string();
        let allowed = if caps.is_empty() {
            "nothing".to_string()
        } else {
            caps.join(", ")
        };
        let summary =
            format!("Add the device \"{name}\" ({id}) for {days} days. It may: {allowed}");
        let approval = self.ask_core(TOOL_DEVICE, &target, &summary)?;
        Ok(json!({"approval": approval, "device": id}))
    }

    /// The wake word (ADR-025). Switching it OFF only reduces access, so it happens at once; switching it
    /// ON opens the microphone, so it is put in front of the owner as an approval like a device.
    pub fn wake_request(&self, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        if !on {
            self.set_voice_settings(Some(false), None)?;
            return Ok(json!({"wake": false}));
        }
        let summary = "Switch the wake word on: JARVIS listens to the microphone for the word \"Jarvis\" (speech is recognised on this Mac only) until you switch it off";
        let approval = self.ask_core(TOOL_WAKE, &json!({"wake": true}).to_string(), summary)?;
        Ok(json!({"wake": self.voice_settings().wake_enabled, "approval": approval}))
    }

    /// Put a voice model download in front of the owner; nothing is fetched until it is approved.
    pub fn models_request(&self, id: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        let m = self
            .models()
            .ok_or_else(|| invalid("voice models are not available"))?;
        let e = crate::models::entry(id).ok_or_else(|| invalid("unknown voice model"))?;
        if m.installed(e) {
            return Ok(json!({"approval": null}));
        }
        let mb = e.files.iter().map(|f| f.bytes).sum::<u64>() / 1_000_000;
        let summary = format!(
            "Download \"{}\" (about {mb} MB) from Hugging Face or GitHub and keep it on this Mac. Each file is checked against a fixed SHA-256 and deleted if it does not match. The download request contains no audio, transcript or personal content",
            e.title
        );
        let approval = self.ask_core(TOOL_MODEL, &json!({"id": id}).to_string(), &summary)?;
        Ok(json!({"approval": approval}))
    }

    pub fn models_remove(&self, id: &str) -> Result<(), JarvisError> {
        self.admit()?;
        self.models()
            .ok_or_else(|| invalid("voice models are not available"))?
            .remove(id)
    }

    pub fn models_view(&self) -> Value {
        match self.models() {
            Some(m) => m.view(),
            None => json!({"models": [], "voice_ready": false, "recognition_ready": false}),
        }
    }

    pub fn attach_models(&self, m: std::sync::Arc<crate::models::Models>) {
        *self
            .models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(m);
    }

    pub(crate) fn models(&self) -> Option<std::sync::Arc<crate::models::Models>> {
        self.models
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Ask to create a temporary agent of one of the fixed profiles.
    pub fn agent_request(&self, profile: &str, hours: i64) -> Result<Value, JarvisError> {
        self.admit()?;
        let hours = hours_ok(hours)?;
        let tools = profile_tools(profile)?;
        let target = json!({"profile": profile, "hours": hours, "tools": tools}).to_string();
        let summary = format!(
            "Create a temporary \"{profile}\" agent for {hours} hours holding {} tools. It holds permissions only and runs nothing yet",
            tools.len()
        );
        let approval = self.ask_core(TOOL_AGENT, &target, &summary)?;
        Ok(json!({"approval": approval}))
    }

    /// Carry out an approved core action. Everything is checked again from the stored target.
    pub(crate) fn run_core_action(
        &self,
        p: &Pending,
        now: i64,
    ) -> Result<crate::approvals::Decided, JarvisError> {
        let result = self.run_core_action_inner(p, now);
        let kind = if result.is_ok() {
            "approval.executed"
        } else {
            "approval.failed"
        };
        self.store.write(|tx| {
            jarvis_store::events::publish_in(tx, &p.id, kind, p.tool.as_bytes()).map(|_| ())
        })?;
        Ok(if result.is_ok() {
            crate::approvals::Decided::Executed { output_len: 0 }
        } else {
            crate::approvals::Decided::Failed
        })
    }

    fn run_core_action_inner(&self, p: &Pending, now: i64) -> Result<(), JarvisError> {
        self.admit()?;
        let t: Value =
            serde_json::from_str(&p.target).map_err(|_| invalid("the action is not readable"))?;
        match p.tool.as_str() {
            TOOL_DEVICE => {
                let id = t["device"]
                    .as_str()
                    .filter(|i| i.starts_with("dev-"))
                    .ok_or_else(|| invalid("no device"))?;
                let days = days_ok(t["days"].as_i64().unwrap_or(0))?;
                Devices::new(&self.store).approve(OWNER, id, now + days * DAY_MS, now)
            }
            TOOL_AGENT => {
                let profile = t["profile"].as_str().ok_or_else(|| invalid("no profile"))?;
                let hours = hours_ok(t["hours"].as_i64().unwrap_or(0))?;
                let tools = profile_tools(profile)?;
                let shown: Vec<String> = t["tools"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                if shown != tools {
                    return Err(invalid("the permissions changed since the request"));
                }
                let id = format!("agent-{}", &jarvis_contracts::new_uuid()[..8]);
                let manifest = Manifest::parse(
                    &json!({"schema_version": 1, "id": id, "version": "1.0.0", "kind": "temporary",
                        "profile": profile, "objective": format!("Temporary {profile} agent created by the owner"),
                        "tools": tools, "context_scope": [], "budget_calls": 100,
                        "expires_at_ms": now + hours * HOUR_MS, "parent": null})
                    .to_string(),
                )?;
                Agents::new(&self.store, agent_policy())
                    .create(&manifest, now)
                    .map(|_| ())
            }
            TOOL_WAKE => {
                if t["wake"] != json!(true) {
                    return Err(invalid("nothing to switch on"));
                }
                self.set_voice_settings(Some(true), None)
            }
            TOOL_MODEL => {
                let id = t["id"].as_str().ok_or_else(|| invalid("no model named"))?;
                self.models()
                    .ok_or_else(|| invalid("voice models are not available"))?
                    .install(id)
            }
            t if t.starts_with(crate::files::PREFIX) => self.run_fs(
                p,
                &serde_json::from_str(&p.target)
                    .map_err(|_| invalid("the action is not readable"))?,
            ),
            t if t.starts_with(crate::proc::PREFIX) => self.run_proc(
                p,
                &serde_json::from_str(&p.target)
                    .map_err(|_| invalid("the action is not readable"))?,
            ),
            t if t.starts_with(crate::ui::PREFIX) => self.run_ui(p),
            t if t.starts_with(crate::agent_memory::PREFIX) => self.run_mem(p),
            t if t.starts_with(crate::effects::PREFIX) => self.run_eff(p),
            t if t.starts_with(crate::web::PREFIX) => self.run_web(
                p,
                &serde_json::from_str(&p.target)
                    .map_err(|_| invalid("the action is not readable"))?,
            ),
            _ => Err(invalid("unknown action")),
        }
    }

    /// Reduces access, so no approval is needed.
    pub fn device_revoke(&self, id: &str) -> Result<Value, JarvisError> {
        Devices::new(&self.store).revoke(OWNER, id, jarvis_contracts::now_unix_ms())?;
        self.devices_view()
    }

    /// Reduces access, so no approval is needed.
    pub fn agent_retire(&self, id: &str) -> Result<Value, JarvisError> {
        Agents::new(&self.store, agent_policy()).retire(id)?;
        self.agents_view()
    }
}

//! JARVIS speaks up (REQ-AMBIENT-ASSISTANT-001, ADR-029). A slow loop watches what the core already knows
//! and tells the owner about it, with no model and no network: a decision that has waited too long is
//! raised again, a task that was running finished or failed, and a short briefing is given once after
//! the app starts. Every notice goes through the existing policy (priority, quiet hours, grouping, rate
//! limit); the briefing is captioned and spoken only while the owner's proactive switch is on. The
//! texts name counts and tools, never the content of the owner's work.

use crate::recovery::Notice;
use crate::Core;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// A decision is raised again once it has waited this long, then at most this often.
pub const REMIND_AFTER_MS: i64 = 5 * 60_000;
pub const REMIND_EVERY_MS: i64 = 15 * 60_000;
const EVERY: Duration = Duration::from_secs(20);

/// The language of the briefing: Italian on a Mac set to Italian, English otherwise.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    It,
    En,
}

pub fn system_lang() -> Lang {
    let out = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();
    let first = out
        .split(['"', '(', ')', ',', '\n', ' '])
        .find(|s| s.len() >= 2 && s.chars().all(|c| c.is_ascii_alphabetic() || c == '-'))
        .unwrap_or("en");
    if first.to_ascii_lowercase().starts_with("it") {
        Lang::It
    } else {
        Lang::En
    }
}

/// What the briefing says: only counts.
pub fn briefing_text(lang: Lang, decisions: usize, running: usize, problems: usize) -> String {
    match lang {
        Lang::It => {
            let d = match decisions {
                0 => "nessuna decisione in attesa".to_string(),
                1 => "una decisione in attesa".to_string(),
                n => format!("{n} decisioni in attesa"),
            };
            let r = match running {
                0 => "nessun lavoro in corso".to_string(),
                1 => "un lavoro in corso".to_string(),
                n => format!("{n} lavori in corso"),
            };
            let p = match problems {
                0 => "nessun problema".to_string(),
                1 => "un problema da guardare".to_string(),
                n => format!("{n} problemi da guardare"),
            };
            format!("Ciao. Ci sono {d}, {r} e {p}.")
        }
        Lang::En => {
            let d = match decisions {
                0 => "no decisions waiting".to_string(),
                1 => "one decision waiting".to_string(),
                n => format!("{n} decisions waiting"),
            };
            let r = match running {
                0 => "nothing running".to_string(),
                n => format!("{n} running"),
            };
            let p = match problems {
                0 => "no problems".to_string(),
                1 => "one problem to look at".to_string(),
                n => format!("{n} problems to look at"),
            };
            format!("Hello. There are {d}, {r} and {p}.")
        }
    }
}

#[derive(Default)]
pub struct Watch {
    first_seen: HashMap<String, i64>,
    last_reminded: HashMap<String, i64>,
    task_states: HashMap<String, String>,
    primed: bool,
    briefed: bool,
}

pub struct AttentionGuard(Arc<AtomicBool>);
impl Drop for AttentionGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Core {
    /// Run the loop for as long as the guard lives.
    pub fn run_attention(self: &Arc<Self>, lang: Lang) -> AttentionGuard {
        let stop = Arc::new(AtomicBool::new(false));
        let (core, flag) = (self.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut w = Watch::default();
            while !flag.load(Ordering::SeqCst) {
                core.attention_tick(&mut w, jarvis_contracts::now_unix_ms(), lang);
                std::thread::sleep(EVERY);
            }
        });
        AttentionGuard(stop)
    }

    /// One look at the core. Public so a test can drive time.
    pub fn attention_tick(&self, w: &mut Watch, now: i64, lang: Lang) {
        let Ok(snap) = crate::api::snapshot(self) else {
            return;
        };
        let Ok(v) = serde_json::from_str::<Value>(&snap) else {
            return;
        };
        let tasks = v["tasks"].as_array().cloned().unwrap_or_default();
        let pending = self.pending_approvals().unwrap_or_default();
        let problems = v["incidents"].as_array().map_or(0, Vec::len);

        // Decisions that have waited: raised again, not too often.
        let live: Vec<String> = pending.iter().map(|p| p.id.clone()).collect();
        w.first_seen.retain(|id, _| live.contains(id));
        w.last_reminded.retain(|id, _| live.contains(id));
        for p in &pending {
            let first = *w.first_seen.entry(p.id.clone()).or_insert(now);
            let last = w.last_reminded.get(&p.id).copied().unwrap_or(i64::MIN / 2);
            if now - first >= REMIND_AFTER_MS && now - last >= REMIND_EVERY_MS {
                w.last_reminded.insert(p.id.clone(), now);
                let _ = self.notifier.notice(&Notice {
                    kind: "approval".into(),
                    text: format!("Still waiting for your decision: {}", p.tool),
                });
            }
        }

        // Tasks that were running and are not any more.
        let mut running = 0usize;
        for t in &tasks {
            let (Some(id), Some(state)) = (t["id"].as_str(), t["state"].as_str()) else {
                continue;
            };
            if matches!(state, "RUNNING" | "QUEUED") {
                running += 1;
            }
            let before = w.task_states.insert(id.to_string(), state.to_string());
            if w.primed && before.is_some_and(|b| matches!(b.as_str(), "RUNNING" | "QUEUED")) {
                let text = match state {
                    "DONE" => Some("A task finished"),
                    "FAILED" | "DEADLINE_EXCEEDED" => Some("A task did not finish"),
                    _ => None,
                };
                if let Some(text) = text {
                    let _ = self.notifier.notice(&Notice {
                        kind: "task".into(),
                        text: text.into(),
                    });
                }
            }
        }

        // The briefing: once, after the first look, only with the owner's proactive switch on.
        if w.primed && !w.briefed && self.proactive_enabled() {
            w.briefed = true;
            let text = briefing_text(lang, pending.len(), running, problems);
            self.push_caption(&text);
            let speaker = self
                .speaker
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            if let Some(s) = speaker {
                let _ = s.say(&text);
            }
        }
        w.primed = true;
    }
}

//! Agent actions that change something outside the run, each behind an approval of the exact action
//! (ADR-043): `memory.remember` and `reminder.set` here; the Google ones follow the same path. The model
//! only proposes. The core validates the arguments, puts the exact action in front of the owner, and runs it
//! only after the owner approves, re-reading what it stored. The audit records the tool and the outcome,
//! never the content.

use crate::agent_pure::{format_instant, parse_rfc3339};
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_memory::{Candidate, MemType, Memory, Sensitivity};
use jarvis_security::approval::Pending;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

pub(crate) const PREFIX: &str = "core.eff.";
const MAX_TEXT: usize = 500;
const MAX_OPEN_REMINDERS: i64 = 200;
const FIVE_YEARS_MS: i64 = 5 * 365 * 86_400_000;

type Results = Mutex<HashMap<String, (bool, String)>>;

fn results() -> &'static Results {
    static R: OnceLock<Results> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, (bool, String)>> {
    results()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The tools that change something and so always ask first.
pub(crate) fn is_effect(tool: &str) -> bool {
    matches!(tool, "memory.remember" | "reminder.set")
}

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn clean_text(v: &Value, what: &str) -> Result<String, JarvisError> {
    let t = v.as_str().unwrap_or_default().trim();
    if t.is_empty() || t.chars().count() > MAX_TEXT || t.chars().any(char::is_control) {
        return Err(invalid(&format!(
            "{what} must be 1 to {MAX_TEXT} characters without control characters"
        )));
    }
    Ok(t.to_string())
}

impl Core {
    /// Validate an effect and put it in front of the owner. Returns the approval to wait for.
    pub(crate) fn effect_request(&self, tool: &str, args: &Value) -> Result<String, JarvisError> {
        self.admit()?;
        let (target, summary) = match tool {
            "memory.remember" => {
                let text = clean_text(&args["text"], "the fact")?;
                (
                    json!({"text": text}).to_string(),
                    format!("Remember this about you: \"{text}\""),
                )
            }
            "reminder.set" => {
                let text = clean_text(&args["text"], "the reminder")?;
                let due = parse_rfc3339(args["due"].as_str().unwrap_or_default())
                    .ok_or_else(|| invalid("due is a date and time like 2026-12-12T09:00:00Z"))?;
                let now = jarvis_contracts::now_unix_ms();
                if due < now - 60_000 || due > now + FIVE_YEARS_MS {
                    return Err(invalid("the reminder time must be in the next five years"));
                }
                (
                    json!({"text": text, "due": due}).to_string(),
                    format!(
                        "Set a reminder for {}: \"{text}\"",
                        format_instant(due / 1_000)
                    ),
                )
            }
            _ => return Err(invalid("unknown action")),
        };
        self.ask_core(&format!("{PREFIX}{tool}"), &target, &summary)
    }

    /// Carry out an approved effect from the stored target, never from what the model said later.
    pub(crate) fn run_eff(&self, p: &Pending) -> Result<(), JarvisError> {
        let tool = p.tool.trim_start_matches(PREFIX).to_string();
        let out = self.run_eff_inner(&tool, &p.target);
        self.audit_tool(
            &tool,
            "",
            if out.is_ok() { "allowed" } else { "failed" },
            if out.is_ok() { "OK" } else { "FAILED" },
        );
        let mut m = lock();
        if m.len() > 200 {
            m.clear();
        }
        match &out {
            Ok(t) => m.insert(p.id.clone(), (true, t.clone())),
            Err(e) => m.insert(p.id.clone(), (false, e.message.clone())),
        };
        out.map(|_| ())
    }

    fn run_eff_inner(&self, tool: &str, target: &str) -> Result<String, JarvisError> {
        let t: Value = serde_json::from_str(target).map_err(|_| invalid("not readable"))?;
        match tool {
            "memory.remember" => {
                let text = clean_text(&t["text"], "the fact")?;
                Memory::new(&self.store, &["user"]).propose(
                    &Candidate {
                        kind: MemType::Semantic,
                        scope: "owner".into(),
                        actor: "owner".into(),
                        body: text,
                        source: "user:approved".into(),
                        confidence: 90,
                        sensitivity: Sensitivity::Normal,
                    },
                    jarvis_contracts::now_unix_ms(),
                )?;
                Ok("remembered".into())
            }
            "reminder.set" => {
                let text = clean_text(&t["text"], "the reminder")?;
                let due = t["due"].as_i64().ok_or_else(|| invalid("no time"))?;
                let open: i64 = self.store.read(|c| {
                    c.query_row("SELECT COUNT(*) FROM reminders WHERE done = 0", [], |r| {
                        r.get(0)
                    })
                })?;
                if open >= MAX_OPEN_REMINDERS {
                    return Err(invalid("too many open reminders: finish some first"));
                }
                let id = format!("rem-{}", &jarvis_contracts::new_uuid()[..8]);
                let now = jarvis_contracts::now_unix_ms();
                self.store.write(|tx| {
                    tx.execute(
                        "INSERT INTO reminders(id, due_at, text, created_at) VALUES (?1, ?2, ?3, ?4)",
                        jarvis_store::rusqlite::params![id, due, text, now],
                    )
                })?;
                Ok("reminder set".into())
            }
            _ => Err(invalid("unknown action")),
        }
    }

    /// The result of an approved effect, once it has run.
    pub(crate) fn effect_result(&self, approval: &str) -> Option<(bool, String)> {
        lock().get(approval).cloned()
    }

    /// Open reminders, soonest first.
    pub fn reminders_view(&self) -> Result<Value, JarvisError> {
        self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT id, due_at, text FROM reminders WHERE done = 0 ORDER BY due_at LIMIT 50",
            )?;
            let rows = st.query_map([], |r| {
                Ok(json!({"id": r.get::<_, String>(0)?, "due": r.get::<_, i64>(1)?, "text": r.get::<_, String>(2)?}))
            })?;
            rows.collect::<Result<Vec<_>, _>>().map(Value::Array)
        })
    }

    /// The owner marks a reminder done. Their own action, so it needs no approval.
    pub fn reminder_done(&self, id: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        self.store
            .write(|tx| tx.execute("UPDATE reminders SET done = 1 WHERE id = ?1", [id]))?;
        Ok(json!({"done": id}))
    }
}

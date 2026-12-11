//! Memory the agent may read (slice 10-1). Read-only. What the agent finds is the owner's own memory, so it
//! stays on the PC unless the owner approved the switch "memory may be shown to the cloud model" (off by
//! default, like the screen switch of ADR-039). Items marked sensitive are never offered, and the audit
//! records the tool and the outcome only, never the query.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_memory::{Memory, Query, Sensitivity, OWNER};
use jarvis_security::approval::Pending;
use serde_json::{json, Value};

pub(crate) const PREFIX: &str = "core.mem.";
const CLOUD: &str = "core.mem.cloud";
const CAL_CLOUD: &str = "core.mem.calendar";
const MAIL_CLOUD: &str = "core.mem.mail";
const MAX_QUERY: usize = 200;
const MAX_ITEMS: usize = 5;
const MAX_ITEM_CHARS: usize = 500;

impl Core {
    /// May the owner's memory be shown to the cloud model? Off unless the owner approved it.
    pub fn memory_cloud_ok(&self) -> bool {
        self.store
            .read(|c| {
                c.query_row("SELECT on_ FROM memory_settings WHERE id = 1", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .map(|v| v == 1)
            .unwrap_or(false)
    }

    /// Switch "memory may be sent to the cloud model". Turning it on shows the owner what it means and waits
    /// for the approval; turning it off needs none.
    pub fn memory_cloud(&self, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        if !on {
            self.store
                .write(|tx| tx.execute("UPDATE memory_settings SET on_ = 0 WHERE id = 1", []))?;
            self.audit_tool("memory.cloud", "", "allowed", "OFF");
            return Ok(json!({"memory_cloud": false}));
        }
        let summary = "Allow what an agent finds in your memory (facts and preferences you told JARVIS; never items marked sensitive) to be sent to the cloud model while it works for you. You can switch this off at any time.";
        let id = self.ask_core(CLOUD, "{}", summary)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    /// May the owner's calendar events be shown to the cloud model? Off unless the owner approved it.
    pub fn calendar_cloud_ok(&self) -> bool {
        self.store
            .read(|c| {
                c.query_row("SELECT on_ FROM calendar_settings WHERE id = 1", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .map(|v| v == 1)
            .unwrap_or(false)
    }

    /// Switch "calendar events may be sent to the cloud model" (ADR-043). Turning it on shows the owner what it
    /// means and waits for the approval; turning it off needs none.
    pub fn calendar_cloud(&self, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        if !on {
            self.store
                .write(|tx| tx.execute("UPDATE calendar_settings SET on_ = 0 WHERE id = 1", []))?;
            self.audit_tool("calendar.cloud", "", "allowed", "OFF");
            return Ok(json!({"calendar_cloud": false}));
        }
        let summary = "Allow the titles and start times of your next calendar events, read from your connected Google Calendar, to be sent to the cloud model while an agent works for you. You can switch this off at any time.";
        let id = self.ask_core(CAL_CLOUD, "{}", summary)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    /// May the text of the owner's mail be shown to the cloud model? Off unless the owner approved it.
    pub fn mail_cloud_ok(&self) -> bool {
        self.store
            .read(|c| {
                c.query_row("SELECT on_ FROM mail_settings WHERE id = 1", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .map(|v| v == 1)
            .unwrap_or(false)
    }

    /// Switch "mail may be sent to the cloud model" (ADR-043). On asks the owner; off needs none.
    pub fn mail_cloud(&self, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        if !on {
            self.store
                .write(|tx| tx.execute("UPDATE mail_settings SET on_ = 0 WHERE id = 1", []))?;
            self.audit_tool("mail.cloud", "", "allowed", "OFF");
            return Ok(json!({"mail_cloud": false}));
        }
        let summary = "Allow the sender, subject and text of mail an agent reads in your connected Gmail to be sent to the cloud model while it works for you. Mail can contain private things and text written by strangers. You can switch this off at any time.";
        let id = self.ask_core(MAIL_CLOUD, "{}", summary)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    pub(crate) fn run_mem(&self, p: &Pending) -> Result<(), JarvisError> {
        if p.tool == MAIL_CLOUD {
            self.store
                .write(|tx| tx.execute("UPDATE mail_settings SET on_ = 1 WHERE id = 1", []))?;
            self.audit_tool("mail.cloud", "", "allowed", "ON");
            return Ok(());
        }
        if p.tool == CAL_CLOUD {
            self.store
                .write(|tx| tx.execute("UPDATE calendar_settings SET on_ = 1 WHERE id = 1", []))?;
            self.audit_tool("calendar.cloud", "", "allowed", "ON");
            return Ok(());
        }
        if p.tool != CLOUD {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "unknown action",
            ));
        }
        self.store
            .write(|tx| tx.execute("UPDATE memory_settings SET on_ = 1 WHERE id = 1", []))?;
        self.audit_tool("memory.cloud", "", "allowed", "ON");
        Ok(())
    }

    /// `memory.search` for the agent loop: a few short, normal-sensitivity items, newest facts first by score.
    pub(crate) fn memory_call(&self, args: &Value) -> Result<String, JarvisError> {
        self.admit()?;
        let q = args["query"].as_str().unwrap_or_default().trim();
        if q.is_empty() || q.chars().count() > MAX_QUERY {
            self.audit_tool("memory.search", "", "refused", "INVALID_ARGUMENT");
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "a short question to look up",
            ));
        }
        let mem = Memory::new(&self.store, &["user", "conversation", "tool"]);
        let hits = mem.search(&Query {
            requester: OWNER.into(),
            scope: None,
            text: q.into(),
            limit: MAX_ITEMS * 2,
            budget: 20_000,
            now: jarvis_contracts::now_unix_ms(),
        })?;
        let items: Vec<Value> = hits
            .into_iter()
            .filter(|h| h.item.sensitivity == Sensitivity::Normal)
            .take(MAX_ITEMS)
            .map(|h| {
                let text: String = h.item.body.chars().take(MAX_ITEM_CHARS).collect();
                json!({"type": h.item.kind.name(), "text": text})
            })
            .collect();
        self.audit_tool("memory.search", "", "allowed", "OK");
        Ok(json!({"items": items}).to_string())
    }
}

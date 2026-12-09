//! Talking with the assistant (REQ-UX-001 voice alternatives, REQ-UX-003 captions, REQ-COGNITIVE-001
//! entry point): one conversation turn stores what the owner said, asks a [`Responder`] for the answer,
//! stores the answer, and speaks it if a speaker is installed. The text of every turn is always kept in
//! the workspace, so nothing that was said aloud exists only as sound. What is spoken is also kept for a
//! short while in a caption list, in memory only (the event log is not encrypted and holds no text).
//!
//! The responder is a trait because the language pipeline lives in a crate that depends on this one. The
//! default says honestly that no model is installed.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::Arc;

pub const MAX_CAPTIONS: usize = 20;
pub const MAX_TURN: usize = 4_000;

/// Turns what the owner said into an answer.
pub trait Responder: Send + Sync {
    fn respond(&self, text: &str) -> Result<String, JarvisError>;
    /// Same, with the recent turns of the conversation (`(role, text)`, oldest first, not including
    /// `text`). Responders that cannot use them ignore them.
    fn respond_in(&self, _history: &[(String, String)], text: &str) -> Result<String, JarvisError> {
        self.respond(text)
    }
}

/// Speaks an answer aloud (the speech engine implements this).
pub trait Say: Send + Sync {
    fn say(&self, text: &str) -> Result<(), JarvisError>;
}

/// The responder until a real pipeline is installed.
pub struct NoModel;

impl Responder for NoModel {
    fn respond(&self, _: &str) -> Result<String, JarvisError> {
        Ok("No language model is installed yet, so I can only keep what you said.".into())
    }
}

#[derive(Default)]
pub struct Captions {
    pub next: u64,
    pub list: VecDeque<(u64, String)>,
}

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

/// How many earlier messages of a conversation a responder may see, and how long each may be.
const HISTORY_MESSAGES: usize = 10;
const HISTORY_CHARS: usize = 1_500;

impl Core {
    /// The last few messages of `conv` before `current` (the message just stored), oldest first.
    fn recent_turns(&self, conv: &str, current: &Value) -> Vec<(String, String)> {
        let current = current.as_str().unwrap_or_default().to_string();
        let rows: Vec<(String, String)> = self
            .store()
            .read(|c| {
                c.prepare(
                    "SELECT role, object_id FROM messages WHERE conversation_id=?1 AND id<>?2 AND format IN ('text','markdown') \
                     ORDER BY rowid DESC LIMIT ?3",
                )?
                .query_map((conv, &current, HISTORY_MESSAGES as i64), |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?
                .collect::<Result<_, _>>()
            })
            .unwrap_or_default();
        rows.into_iter()
            .rev()
            .filter_map(|(role, object)| {
                let bytes = self.store().get_object(&object).ok().flatten()?;
                let text: String = String::from_utf8_lossy(&bytes)
                    .chars()
                    .take(HISTORY_CHARS)
                    .collect();
                Some((role, text))
            })
            .collect()
    }

    /// Show `text` as a caption (the words of whatever is being spoken).
    pub fn push_caption(&self, text: &str) {
        let mut c = self
            .captions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        c.next += 1;
        let n = c.next;
        c.list.push_back((n, text.chars().take(MAX_TURN).collect()));
        while c.list.len() > MAX_CAPTIONS {
            c.list.pop_front();
        }
    }

    /// Captions after sequence number `after`, oldest first.
    pub fn captions(&self, after: u64) -> Value {
        let c = self
            .captions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        json!({"last": c.next, "captions": c.list.iter().filter(|(n, _)| *n > after).map(|(n, t)| json!({"seq": n, "text": t})).collect::<Vec<_>>()})
    }

    /// Set by the speech engine around every utterance; shown in the snapshot so interfaces can follow.
    pub fn set_speaking(&self, on: bool) {
        self.speaking.store(on, Ordering::SeqCst);
    }

    pub fn speaking(&self) -> bool {
        self.speaking.load(Ordering::SeqCst)
    }

    pub fn thinking(&self) -> bool {
        self.thinking.load(Ordering::SeqCst) > 0
    }

    pub fn set_responder(&self, r: Arc<dyn Responder>) {
        *self
            .responder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = r;
    }

    pub fn set_speaker(&self, s: Arc<dyn Say>) {
        *self
            .speaker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(s);
    }

    /// Speak a fixed sentence with the current voice settings, so the owner can hear a voice before
    /// choosing it. The text is not an input: nothing the owner or a model wrote reaches the speaker.
    pub fn preview_voice(&self) -> Result<(), JarvisError> {
        let speaker = self
            .speaker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        match speaker {
            Some(s) => s.say("Hello, I am JARVIS. This is how my voice sounds."),
            None => Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "no speaker is installed",
            )),
        }
    }

    pub fn clear_speaker(&self) {
        *self
            .speaker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    /// One turn. `speak` asks for the answer to be spoken too (when a speaker is installed); the text is
    /// stored either way. Returns the conversation, both message ids and the answer.
    pub fn converse(
        &self,
        project: &str,
        conversation: Option<&str>,
        text: &str,
        speak: bool,
    ) -> Result<Value, JarvisError> {
        if text.trim().is_empty()
            || text.len() > MAX_TURN
            || text.chars().any(|c| c.is_control() && c != '\n')
        {
            return Err(bad(
                "a turn is 1 to 4000 characters of text without control characters",
            ));
        }
        // The owner's words are kept first: whatever happens next, they are not lost.
        let said = self.add_message(project, conversation, "user", "text", text)?;
        let conv = said["conversation"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        struct Thinking<'a>(&'a Core);
        impl Drop for Thinking<'_> {
            fn drop(&mut self) {
                self.0.thinking.fetch_sub(1, Ordering::SeqCst);
            }
        }
        self.thinking.fetch_add(1, Ordering::SeqCst);
        let _t = Thinking(self);
        let responder = self
            .responder
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        // The owner's files first, and only locally: when they clearly answer, no model is asked.
        let reply = match self.knowledge_reply(text) {
            Some(r) => r,
            None => responder.respond_in(&self.recent_turns(&conv, &said["message"]), text)?,
        };
        // A long answer is cut at a character boundary rather than thrown away.
        let reply: String = if reply.len() > MAX_TURN {
            let cut: String = reply.chars().take(MAX_TURN / 4 * 3).collect();
            format!("{}…", cut.trim_end())
        } else {
            reply
        };
        if reply.trim().is_empty() {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "the answer was empty",
            ));
        }
        let answered = self.add_message(project, Some(&conv), "assistant", "markdown", &reply)?;
        let speaker = self
            .speaker
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let spoken = match (speak, speaker) {
            (true, Some(s)) => s.say(&reply).is_ok(),
            _ => false,
        };
        let _ = self.store().write(|tx| {
            jarvis_store::events::publish_in(tx, "conversation", "conversation.turn", json!({"chars_in": text.chars().count(), "chars_out": reply.chars().count(), "spoken": spoken}).to_string().as_bytes())?;
            Ok(())
        });
        Ok(
            json!({"conversation": conv, "message": said["message"], "reply_message": answered["message"], "reply": reply, "spoken": spoken}),
        )
    }
}

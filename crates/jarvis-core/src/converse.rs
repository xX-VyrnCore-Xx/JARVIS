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

impl Core {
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
            None => responder.respond(text)?,
        };
        if reply.trim().is_empty() || reply.len() > MAX_TURN {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "the answer was empty or too long",
            ));
        }
        let answered = self.add_message(project, Some(&conv), "assistant", "text", &reply)?;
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

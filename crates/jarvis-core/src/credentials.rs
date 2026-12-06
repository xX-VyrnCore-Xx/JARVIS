//! API keys and app tokens entered by the owner (M10). They go to the Keychain and nowhere else: not
//! the database, the configuration, events, the idempotency record, logs or any reply. The owner
//! can see only whether a slot holds a key, never the key. Only the fixed slots below exist; a slot
//! for an app does not mean a connector for that app exists, and the view says which is which.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::keystore::KeyStore;
use serde_json::{json, Value};
use std::sync::Arc;

const NO_KEYCHAIN: &str = "the Keychain is not available, so no key can be stored";
const MIN_LEN: usize = 8;
const MAX_LEN: usize = 400;

struct Slot {
    id: &'static str,
    label: &'static str,
    group: &'static str,
    /// What reads this key today. `None` means nothing does: the key is only kept.
    used_by: Option<&'static str>,
    note: &'static str,
}

static SLOTS: [Slot; 10] = [
    Slot {
        id: "provider:nvidia-nim",
        label: "NVIDIA NIM",
        group: "ai",
        used_by: Some("Cloud answers"),
        note: "The conversation, never memory or files, is sent",
    },
    Slot {
        id: "connector:github",
        label: "GitHub",
        group: "apps",
        used_by: Some("Reading your repositories (nothing can be changed)"),
        note: "A personal access token with the narrowest scope you need",
    },
    Slot {
        id: "connector:gmail",
        label: "Gmail",
        group: "apps",
        used_by: Some(
            "Reading the unread count and the newest senders and subjects (never the text)",
        ),
        note: "Filled by signing in with Google: you do not type it",
    },
    Slot {
        id: "connector:google-calendar",
        label: "Google Calendar",
        group: "apps",
        used_by: Some("Reading your next events (nothing can be changed)"),
        note: "Filled by signing in with Google: you do not type it",
    },
    Slot {
        id: "connector:google-client-id",
        label: "Google client id",
        group: "apps",
        used_by: Some("Signing in to Gmail and Calendar"),
        note: "From your own Google Cloud project: an OAuth client of type desktop app",
    },
    Slot {
        id: "connector:google-client-secret",
        label: "Google client secret",
        group: "apps",
        used_by: Some("Signing in to Gmail and Calendar"),
        note: "The secret of that same OAuth client",
    },
    Slot {
        id: "connector:google-drive",
        label: "Google Drive",
        group: "apps",
        used_by: None,
        note: "Drive normally needs a sign-in flow that JARVIS does not have yet",
    },
    Slot {
        id: "connector:slack",
        label: "Slack",
        group: "apps",
        used_by: None,
        note: "A bot token limited to the channels you choose",
    },
    Slot {
        id: "connector:notion",
        label: "Notion",
        group: "apps",
        used_by: None,
        note: "An integration token shared with the pages you choose",
    },
    Slot {
        id: "connector:linear",
        label: "Linear",
        group: "apps",
        used_by: None,
        note: "A personal API key",
    },
];

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

impl Core {
    /// Give the core the store that holds the owner's keys (the Keychain in the daemon).
    pub fn attach_credentials(&self, keys: Arc<dyn KeyStore>) {
        *self
            .credentials
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(keys);
    }

    pub(crate) fn credential_store(&self) -> Result<Arc<dyn KeyStore>, JarvisError> {
        self.credentials
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| JarvisError::new(ErrorCode::CapabilityUnavailable, NO_KEYCHAIN))
    }

    fn slot(id: &str) -> Result<&'static Slot, JarvisError> {
        SLOTS
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| invalid("unknown key slot"))
    }

    /// Which slots hold a key. Values are never read out of the Keychain into the reply.
    pub fn credentials_view(&self) -> Result<Value, JarvisError> {
        let store = self.credential_store().ok();
        let slots: Vec<Value> = SLOTS
            .iter()
            .map(|s| {
                let saved = store.as_ref().is_some_and(|k| k.get(s.id).is_ok());
                json!({"id": s.id, "label": s.label, "group": s.group, "saved": saved,
                    "used_by": s.used_by, "note": s.note})
            })
            .collect();
        let reason = if store.is_some() {
            Value::Null
        } else {
            json!(NO_KEYCHAIN)
        };
        Ok(json!({"keychain": store.is_some(), "slots": slots, "reason": reason}))
    }

    /// Store a key in the Keychain. The reply never contains it, and neither does any error.
    pub fn credential_set(&self, id: &str, value: &str) -> Result<Value, JarvisError> {
        let slot = Self::slot(id)?;
        let value = value.trim();
        if value.len() < MIN_LEN || value.len() > MAX_LEN {
            return Err(invalid("a key is 8 to 400 characters"));
        }
        if value.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(invalid("a key has no spaces or line breaks"));
        }
        self.credential_store()?.put(slot.id, value.as_bytes())?;
        // From now on the log and the cloud filter hide this exact key, whatever its shape.
        self.classifier().register_live_secret(value);
        Ok(json!({"id": slot.id, "saved": true}))
    }

    /// Remove a key from the Keychain.
    pub fn credential_clear(&self, id: &str) -> Result<Value, JarvisError> {
        let slot = Self::slot(id)?;
        self.credential_store()?.delete(slot.id)?;
        Ok(json!({"id": slot.id, "saved": false}))
    }
}

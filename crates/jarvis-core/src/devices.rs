//! A read-only view of paired devices (M10, "connect the engines", sixth engine). It lists what is
//! paired with this Mac and in which state; it never shows a device's public key and cannot pair,
//! approve anything: adding a device is a separate request that the owner must approve.

use crate::Core;
use jarvis_contracts::JarvisError;
use jarvis_devices::{Devices, State};
use serde_json::{json, Value};

impl Core {
    pub fn devices_view(&self) -> Result<Value, JarvisError> {
        let now = jarvis_contracts::now_unix_ms();
        let devices: Vec<Value> = Devices::new(&self.store)
            .list()?
            .into_iter()
            .map(|d| {
                let state = match d.state {
                    State::Pending => "pending",
                    State::Revoked => "revoked",
                    State::Approved if d.expires_at <= now => "expired",
                    State::Approved => "approved",
                };
                let name: String = d
                    .name
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(80)
                    .collect();
                json!({"id": d.id, "name": name, "state": state, "capabilities": d.capabilities,
                    "expires_at": d.expires_at})
            })
            .collect();
        Ok(json!({
            "pairing": "approval",
            "reason": "a device is added only after you approve it, and a paired device receives nothing yet because sync is not connected",
            "devices": devices,
        }))
    }
}

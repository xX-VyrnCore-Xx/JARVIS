//! Versioned state for a spatial client (M9, REQ-PLATFORMS-002). The core publishes the synced
//! items as a document with a schema version; a client that reads it never writes back and
//! needs no change in the core. A newer core may add fields, which an older client ignores; a
//! version the client does not know is refused with the reason. `MockClient` is the prototype: it
//! holds a scene of anchors, built from a document and kept current from the change feed.

use crate::{Change, Devices, Sync};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Schema versions the core can publish.
pub const SCHEMAS: [u32; 2] = [1, 2];
/// The device must offer this capability to read the state.
pub const CAPABILITY: &str = "spatial.view";

fn invalid(m: impl Into<String>) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

/// The state as one document at `schema`. Version 2 only adds fields to version 1.
pub fn export_state(
    store: &Store,
    device: &str,
    schema: u32,
    now: i64,
) -> Result<String, JarvisError> {
    if !SCHEMAS.contains(&schema) {
        return Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            format!("schema {schema} is not published; known: 1, 2"),
        ));
    }
    let d = Devices::new(store).authorize(device, now)?;
    if !d.capabilities.iter().any(|c| c == CAPABILITY) {
        return Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            "the device does not offer spatial.view",
        ));
    }
    let sync = Sync::new(store);
    let (items, cursor) = sync.snapshot()?;
    let items: Vec<Value> = items
        .iter()
        .map(|i| {
            let mut v = json!({"key": i.key, "rev": i.rev, "value": i.value});
            if schema >= 2 {
                v["kind"] = json!(i.key.split('/').next().unwrap_or(""));
            }
            v
        })
        .collect();
    let mut doc = json!({"schema": schema, "cursor": cursor, "items": items});
    if schema >= 2 {
        doc["generated_at"] = json!(now);
    }
    Ok(doc.to_string())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Anchor {
    pub rev: i64,
    pub label: String,
}

/// A prototype spatial client. It sees only documents and change records, never the store.
#[derive(Default)]
pub struct MockClient {
    cursor: i64,
    anchors: BTreeMap<String, Anchor>,
}

impl MockClient {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the scene with a document. Unknown fields are ignored; an unknown schema is not.
    pub fn load(&mut self, doc: &str) -> Result<(), JarvisError> {
        let v: Value = serde_json::from_str(doc).map_err(|_| invalid("not a state document"))?;
        let schema = v.get("schema").and_then(Value::as_u64);
        match schema {
            Some(1 | 2) => {}
            Some(n) => {
                return Err(JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    format!("this client reads schema 1 and 2, not {n}"),
                ))
            }
            None => return Err(invalid("the document has no schema version")),
        }
        let cursor = v
            .get("cursor")
            .and_then(Value::as_i64)
            .ok_or_else(|| invalid("the document has no cursor"))?;
        let mut anchors = BTreeMap::new();
        for it in v
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("no items"))?
        {
            let key = it
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("item without key"))?;
            let rev = it
                .get("rev")
                .and_then(Value::as_i64)
                .ok_or_else(|| invalid("item without rev"))?;
            let value = it.get("value").and_then(Value::as_str).unwrap_or("");
            anchors.insert(
                key.to_string(),
                Anchor {
                    rev,
                    label: value.to_string(),
                },
            );
        }
        self.cursor = cursor;
        self.anchors = anchors;
        Ok(())
    }

    /// Keep the scene current from the change feed; an older revision never replaces a newer one.
    pub fn apply(&mut self, changes: &[Change]) {
        for c in changes {
            let newer = self
                .anchors
                .get(&c.item.key)
                .is_none_or(|a| c.item.rev > a.rev);
            if newer {
                self.anchors.insert(
                    c.item.key.clone(),
                    Anchor {
                        rev: c.item.rev,
                        label: c.item.value.clone(),
                    },
                );
            }
            self.cursor = self.cursor.max(c.cursor);
        }
    }

    pub fn cursor(&self) -> i64 {
        self.cursor
    }

    pub fn scene(&self) -> &BTreeMap<String, Anchor> {
        &self.anchors
    }
}

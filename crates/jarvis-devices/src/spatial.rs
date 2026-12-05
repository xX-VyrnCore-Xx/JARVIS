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

/// One task in the scene, shown by what it is doing. The client never holds what a task says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Orb {
    pub state: &'static str,
    pub seq: i64,
}

/// What a task event means for the scene. Anything else is not a task state and is ignored.
fn orb_state(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "task.queued" => "queued",
        "task.progress" | "task.resumed" => "running",
        "task.paused" => "paused",
        "task.cancel_requested" => "stopping",
        "task.done" => "done",
        "task.cancelled" => "cancelled",
        "task.deadline_exceeded" => "late",
        _ => return None,
    })
}

/// A prototype spatial client that follows the core's live event stream (REQ-SPATIAL-900). It takes
/// frames exactly as the core emits them (`{"cursor":..,"events":[..]}`), keeps an orb per task and a
/// count of incidents, and never reads an event's payload: a headset sees what is happening, not what
/// was said. A frame is applied whole or not at all; a repeated frame or an old event changes nothing.
#[derive(Default)]
pub struct EventClient {
    cursor: i64,
    orbs: BTreeMap<String, Orb>,
    incidents: u32,
    ignored: u64,
}

impl EventClient {
    pub fn new() -> Self {
        Self::default()
    }

    /// Apply one frame. Returns how many events changed the scene.
    pub fn consume(&mut self, frame: &str) -> Result<usize, JarvisError> {
        let v: Value = serde_json::from_str(frame).map_err(|_| invalid("not an event frame"))?;
        let cursor = v
            .get("cursor")
            .and_then(Value::as_i64)
            .ok_or_else(|| invalid("the frame has no cursor"))?;
        let events = v
            .get("events")
            .and_then(Value::as_array)
            .ok_or_else(|| invalid("the frame has no events"))?;
        // Check every event first so a broken frame leaves the scene as it was.
        let mut parsed = Vec::new();
        for e in events {
            let gseq = e
                .get("gseq")
                .and_then(Value::as_i64)
                .ok_or_else(|| invalid("an event has no gseq"))?;
            let seq = e
                .get("seq")
                .and_then(Value::as_i64)
                .ok_or_else(|| invalid("an event has no seq"))?;
            let kind = e
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("an event has no kind"))?;
            let aggregate = e
                .get("aggregate")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("an event has no aggregate"))?;
            parsed.push((gseq, seq, kind, aggregate));
        }
        let mut changed = 0;
        for (gseq, seq, kind, aggregate) in parsed {
            if gseq <= self.cursor {
                continue; // already seen: a repeated frame changes nothing
            }
            if let Some(state) = orb_state(kind) {
                let newer = self.orbs.get(aggregate).is_none_or(|o| seq > o.seq);
                if newer {
                    self.orbs.insert(aggregate.to_string(), Orb { state, seq });
                    changed += 1;
                }
            } else if kind == "incident.opened" {
                self.incidents += 1;
                changed += 1;
            } else {
                self.ignored += 1;
            }
            self.cursor = self.cursor.max(gseq);
        }
        self.cursor = self.cursor.max(cursor);
        Ok(changed)
    }

    pub fn cursor(&self) -> i64 {
        self.cursor
    }

    pub fn scene(&self) -> &BTreeMap<String, Orb> {
        &self.orbs
    }

    pub fn incidents(&self) -> u32 {
        self.incidents
    }

    /// Events of kinds the client does not draw (conversation, voice, approvals, ...).
    pub fn ignored(&self) -> u64 {
        self.ignored
    }
}

#[cfg(test)]
mod event_client_tests {
    use super::EventClient;
    use serde_json::json;

    fn frame(cursor: i64, events: &[(i64, &str, i64, &str)]) -> String {
        let ev: Vec<_> = events
            .iter()
            .map(|(g, a, s, k)| json!({"gseq": g, "aggregate": a, "seq": s, "kind": k, "payload": "PRIVATE-TEXT", "at": 1}))
            .collect();
        json!({"cursor": cursor, "events": ev}).to_string()
    }

    #[test]
    fn follows_task_states_ignores_the_rest_and_is_idempotent() {
        let mut c = EventClient::new();
        let f1 = frame(
            3,
            &[
                (1, "t1", 1, "task.queued"),
                (2, "t1", 2, "task.progress"),
                (3, "x", 1, "conversation.turn"),
            ],
        );
        assert_eq!(c.consume(&f1).unwrap(), 2);
        assert_eq!(c.scene()["t1"].state, "running");
        assert_eq!((c.cursor(), c.ignored()), (3, 1));
        // The same frame again, and an older event, change nothing.
        assert_eq!(c.consume(&f1).unwrap(), 0);
        assert_eq!(
            c.consume(&frame(4, &[(4, "t1", 1, "task.queued")]))
                .unwrap(),
            0
        );
        assert_eq!(c.scene()["t1"].state, "running");
        assert_eq!(c.cursor(), 4);
        assert_eq!(
            c.consume(&frame(
                6,
                &[(5, "t1", 3, "task.done"), (6, "i", 1, "incident.opened")]
            ))
            .unwrap(),
            2
        );
        assert_eq!((c.scene()["t1"].state, c.incidents()), ("done", 1));
        // An idle frame only moves the cursor.
        assert_eq!(c.consume(&frame(9, &[])).unwrap(), 0);
        assert_eq!(c.cursor(), 9);
    }

    #[test]
    fn a_broken_frame_changes_nothing() {
        let mut c = EventClient::new();
        c.consume(&frame(1, &[(1, "t1", 1, "task.queued")]))
            .unwrap();
        for bad in [
            "garbage".to_string(),
            json!({"events": []}).to_string(),
            json!({"cursor": 5}).to_string(),
            json!({"cursor": 5, "events": [{"gseq": 2, "aggregate": "t1", "seq": 2, "kind": "task.done"},
                {"gseq": 3, "seq": 1, "kind": "task.done"}]})
            .to_string(),
        ] {
            assert!(c.consume(&bad).is_err(), "{bad}");
        }
        assert_eq!((c.scene()["t1"].state, c.cursor()), ("queued", 1));
    }
}

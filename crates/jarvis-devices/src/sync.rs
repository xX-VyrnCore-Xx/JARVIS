//! Sync (M9, REQ-DEVICES-002): the core holds the authoritative revision of each synced item
//! (session, task and preference state). A device writes against the revision it last saw; a write
//! on a stale revision is a conflict and changes nothing. Every accepted change gets a cursor, and
//! a device that reconnects resumes from the cursor it acknowledged. Values that look like secrets
//! are refused: a handoff carries references, not credentials.

use crate::Devices;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension};

pub const MAX_VALUE: usize = 64 * 1024;
const KINDS: [&str; 3] = ["session/", "task/", "preference/"];

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub key: String,
    pub rev: i64,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Put {
    Accepted {
        rev: i64,
        cursor: i64,
    },
    /// The device wrote on an old revision. Nothing changed; this is what the core holds.
    Conflict {
        current: Item,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub cursor: i64,
    pub item: Item,
    pub device: String,
}

pub struct Sync<'a> {
    store: &'a Store,
    devices: Devices<'a>,
}

fn key_ok(k: &str) -> bool {
    k.len() <= 120
        && KINDS.iter().any(|p| k.starts_with(p) && k.len() > p.len())
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'))
}

impl<'a> Sync<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self {
            store,
            devices: Devices::new(store),
        }
    }

    /// Write `value` for `key` on top of revision `base_rev` (0 for a new item).
    pub fn put(
        &self,
        device: &str,
        key: &str,
        base_rev: i64,
        value: &str,
        now: i64,
    ) -> Result<Put, JarvisError> {
        self.devices.authorize(device, now)?;
        if !key_ok(key) {
            return Err(invalid(
                "key must be session/, task/ or preference/ and a short name",
            ));
        }
        if value.len() > MAX_VALUE {
            return Err(JarvisError::new(
                ErrorCode::ResourceExhausted,
                "value is too large to sync",
            ));
        }
        if !jarvis_privacy::patterns::secret_spans(value).is_empty() {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "a secret is not synced: hand off a reference instead",
            ));
        }
        self.store.write(|tx| {
            let cur: Option<(i64, String)> = tx
                .query_row(
                    "SELECT rev, value FROM dev_sync WHERE key = ?1",
                    [key],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let rev = cur.as_ref().map_or(0, |c| c.0);
            if rev != base_rev {
                let (rev, value) = cur.unwrap_or((0, String::new()));
                return Ok(Put::Conflict {
                    current: Item {
                        key: key.to_string(),
                        rev,
                        value,
                    },
                });
            }
            let next = rev + 1;
            tx.execute(
                "INSERT INTO dev_sync(key, rev, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET rev = ?2, value = ?3",
                params![key, next, value],
            )?;
            tx.execute(
                "INSERT INTO dev_sync_log(key, rev, value, device, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![key, next, value, device, now],
            )?;
            Ok(Put::Accepted {
                rev: next,
                cursor: tx.last_insert_rowid(),
            })
        })
    }

    pub fn get(&self, key: &str) -> Result<Option<Item>, JarvisError> {
        self.store.read(|c| {
            c.query_row(
                "SELECT rev, value FROM dev_sync WHERE key = ?1",
                [key],
                |r| {
                    Ok(Item {
                        key: key.to_string(),
                        rev: r.get(0)?,
                        value: r.get(1)?,
                    })
                },
            )
            .optional()
        })
    }

    /// Every item and the cursor it is current as of, read together.
    pub fn snapshot(&self) -> Result<(Vec<Item>, i64), JarvisError> {
        self.store.read(|c| {
            let cursor: i64 = c.query_row(
                "SELECT COALESCE(MAX(cursor), 0) FROM dev_sync_log",
                [],
                |r| r.get(0),
            )?;
            let mut st = c.prepare("SELECT key, rev, value FROM dev_sync ORDER BY key")?;
            let items = st
                .query_map([], |r| {
                    Ok(Item {
                        key: r.get(0)?,
                        rev: r.get(1)?,
                        value: r.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((items, cursor))
        })
    }

    /// Changes after `cursor`, oldest first, at most `limit` (1 to 500).
    pub fn changes_since(
        &self,
        device: &str,
        cursor: i64,
        limit: usize,
        now: i64,
    ) -> Result<Vec<Change>, JarvisError> {
        self.devices.authorize(device, now)?;
        let limit = i64::try_from(limit.clamp(1, 500)).unwrap_or(500);
        self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT cursor, key, rev, value, device FROM dev_sync_log WHERE cursor > ?1 ORDER BY cursor LIMIT ?2",
            )?;
            let rows = st
                .query_map(params![cursor, limit], |r| {
                    Ok(Change {
                        cursor: r.get(0)?,
                        item: Item {
                            key: r.get(1)?,
                            rev: r.get(2)?,
                            value: r.get(3)?,
                        },
                        device: r.get(4)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>();
            rows
        })
    }

    /// The device has applied everything up to `cursor`. It never moves backwards.
    pub fn ack(&self, device: &str, cursor: i64, now: i64) -> Result<(), JarvisError> {
        self.devices.authorize(device, now)?;
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO dev_cursors(device_id, cursor) VALUES (?1, ?2)
                 ON CONFLICT(device_id) DO UPDATE SET cursor = MAX(cursor, ?2)",
                params![device, cursor],
            )
            .map(|_| ())
        })
    }

    /// Where a reconnecting device left off.
    pub fn resume_cursor(&self, device: &str, now: i64) -> Result<i64, JarvisError> {
        self.devices.authorize(device, now)?;
        self.store.read(|c| {
            c.query_row(
                "SELECT cursor FROM dev_cursors WHERE device_id = ?1",
                [device],
                |r| r.get(0),
            )
            .optional()
            .map(|v| v.unwrap_or(0))
        })
    }
}

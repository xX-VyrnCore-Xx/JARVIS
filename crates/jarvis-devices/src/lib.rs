//! Connected devices (M9, REQ-DEVICES-001): a registry of paired devices and a connection check.
//! A device asks to pair with its public key; only the owner approves it, and approval can expire
//! or be revoked. To connect, an approved device signs a fresh one-use challenge with its private
//! key, which never leaves the device. This crate decides who may connect; it opens no port.

mod delegation;
mod platform;
mod spatial;
mod sync;

pub use delegation::{
    result_message, route, Delegation, Grant, GrantRequest, Op, Outcome, Route, MAX_GRANT_TTL_MS,
    MAX_GRANT_USES,
};
pub use platform::{all_adapters, Negotiation, Platform};
pub use spatial::{
    export_state, Anchor, EventClient, MockClient, Orb, CAPABILITY as SPATIAL_CAPABILITY, SCHEMAS,
};
pub use sync::{Change, Item, Put, Sync, MAX_VALUE};

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::provenance;
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::io::Read;

pub const OWNER: &str = "owner";
/// A challenge is answered within this time or not at all.
pub const CHALLENGE_TTL_MS: i64 = 60_000;
const MAX_CAPS: usize = 32;

fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}
fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Pending,
    Approved,
    Revoked,
}

impl State {
    fn parse(s: &str) -> Self {
        match s {
            "approved" => Self::Approved,
            "revoked" => Self::Revoked,
            _ => Self::Pending,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub public_key: String,
    pub capabilities: Vec<String>,
    pub state: State,
    /// Approval stops counting at this time (milliseconds); 0 until approved.
    pub expires_at: i64,
}

pub struct Devices<'a> {
    store: &'a Store,
}

fn id_of(public_key: &str) -> String {
    let h = Sha256::digest(public_key.as_bytes());
    format!(
        "dev-{}",
        h.iter()
            .take(8)
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    )
}

fn message(id: &str, nonce: &str) -> Vec<u8> {
    format!("jarvis-device-connect|{id}|{nonce}").into_bytes()
}

/// What a device signs to prove it holds the private key.
pub fn challenge_message(id: &str, nonce: &str) -> Vec<u8> {
    message(id, nonce)
}

pub(crate) fn fresh_nonce() -> Result<String, JarvisError> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|_| JarvisError::new(ErrorCode::CapabilityUnavailable, "no entropy source"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn cap_ok(c: &str) -> bool {
    !c.is_empty()
        && c.len() <= 40
        && c.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'_')
}

impl<'a> Devices<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// A device asks to be paired. It stays pending until the owner approves it. Asking again with
    /// the same key returns the same id; a revoked key cannot ask again.
    pub fn request_pairing(
        &self,
        name: &str,
        public_key: &str,
        capabilities: &[&str],
        now: i64,
    ) -> Result<String, JarvisError> {
        let key_ok = public_key.len() == 64 && public_key.bytes().all(|b| b.is_ascii_hexdigit());
        if name.trim().is_empty() || name.len() > 80 || !key_ok {
            return Err(invalid(
                "a device needs a name and a 32-byte public key (hex)",
            ));
        }
        if capabilities.len() > MAX_CAPS || !capabilities.iter().all(|c| cap_ok(c)) {
            return Err(invalid("capabilities are short lowercase names"));
        }
        let id = id_of(public_key);
        let caps = capabilities.join(",");
        self.store
            .write(|tx| {
                let state: Option<String> = tx
                    .query_row("SELECT state FROM dev_devices WHERE id = ?1", [&id], |r| r.get(0))
                    .optional()?;
                if state.as_deref() == Some("revoked") {
                    return Ok(Err(denied("this device was revoked")));
                }
                if state.is_none() {
                    tx.execute(
                        "INSERT INTO dev_devices(id, name, public_key, capabilities, state, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, 'pending', ?5, 0)",
                        params![id, name, public_key, caps, now],
                    )?;
                }
                Ok(Ok(()))
            })??;
        Ok(id)
    }

    /// Owner only. Approval lasts until `expires_at`.
    pub fn approve(
        &self,
        actor: &str,
        id: &str,
        expires_at: i64,
        now: i64,
    ) -> Result<(), JarvisError> {
        if actor != OWNER {
            return Err(denied("only the owner approves a device"));
        }
        if expires_at <= now {
            return Err(invalid("an approval must end in the future"));
        }
        self.store
            .write(|tx| {
                let state: Option<String> = tx
                    .query_row("SELECT state FROM dev_devices WHERE id = ?1", [id], |r| r.get(0))
                    .optional()?;
                Ok(match state.as_deref() {
                    None => Err(invalid("no such device")),
                    Some("revoked") => Err(denied("a revoked device cannot be approved again")),
                    Some(_) => {
                        tx.execute(
                            "UPDATE dev_devices SET state = 'approved', expires_at = ?2, approved_at = ?3 WHERE id = ?1",
                            params![id, expires_at, now],
                        )?;
                        Ok(())
                    }
                })
            })?
    }

    /// Owner only. Takes effect at once, also for a challenge already issued.
    pub fn revoke(&self, actor: &str, id: &str, now: i64) -> Result<(), JarvisError> {
        if actor != OWNER {
            return Err(denied("only the owner revokes a device"));
        }
        let n = self.store.write(|tx| {
            tx.execute(
                "UPDATE dev_devices SET state = 'revoked', revoked_at = ?2 WHERE id = ?1",
                params![id, now],
            )
        })?;
        if n == 0 {
            return Err(invalid("no such device"));
        }
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<Device>, JarvisError> {
        self.store.read(|c| {
            let mut st = c.prepare(
                "SELECT id, name, public_key, capabilities, state, expires_at FROM dev_devices ORDER BY created_at, id",
            )?;
            let rows = st
                .query_map([], |r| {
                    let caps: String = r.get(3)?;
                    let state: String = r.get(4)?;
                    Ok(Device {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        public_key: r.get(2)?,
                        capabilities: caps
                            .split(',')
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .collect(),
                        state: State::parse(&state),
                        expires_at: r.get(5)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>();
            rows
        })
    }

    /// The device if it is paired, approved, unexpired and not revoked.
    pub fn authorize(&self, id: &str, now: i64) -> Result<Device, JarvisError> {
        self.live(id, now)
    }

    fn live(&self, id: &str, now: i64) -> Result<Device, JarvisError> {
        let d = self
            .list()?
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| denied("device is not paired"))?;
        match d.state {
            State::Pending => Err(denied("device is not approved")),
            State::Revoked => Err(denied("device was revoked")),
            State::Approved if d.expires_at <= now => Err(denied("device approval expired")),
            State::Approved => Ok(d),
        }
    }

    /// A one-use nonce for an approved device to sign. Unknown, pending, revoked and expired
    /// devices get nothing.
    pub fn challenge(&self, id: &str, now: i64) -> Result<String, JarvisError> {
        self.live(id, now)?;
        let nonce = fresh_nonce()?;
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO dev_challenges(nonce, device_id, issued_at) VALUES (?1, ?2, ?3)",
                params![nonce, id, now],
            )
            .map(|_| ())
        })?;
        Ok(nonce)
    }

    /// The device signed the challenge. The nonce is spent even when the answer is wrong, so a
    /// guess cannot be retried; it is also refused after its time or after revocation.
    pub fn connect(
        &self,
        id: &str,
        nonce: &str,
        signature: &str,
        now: i64,
    ) -> Result<Device, JarvisError> {
        let issued: Option<i64> = self.store.write(|tx| {
            let at: Option<i64> = tx
                .query_row(
                    "SELECT issued_at FROM dev_challenges WHERE nonce = ?1 AND device_id = ?2",
                    params![nonce, id],
                    |r| r.get(0),
                )
                .optional()?;
            tx.execute("DELETE FROM dev_challenges WHERE nonce = ?1", [nonce])?;
            Ok(at)
        })?;
        let issued = issued.ok_or_else(|| denied("unknown or already used challenge"))?;
        if now - issued > CHALLENGE_TTL_MS || now < issued {
            return Err(denied("challenge expired"));
        }
        let d = self.live(id, now)?;
        if !provenance::verify(&d.public_key, &message(id, nonce), signature) {
            return Err(denied("signature does not match the paired key"));
        }
        Ok(d)
    }
}

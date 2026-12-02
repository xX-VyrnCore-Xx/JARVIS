//! Key management for objects encrypted at rest (REQ-DATA-001): one master key per key id in the
//! key store (Keychain in production), subkeys derived per purpose, rotation, retirement.
//!
//! Layout in the key store: `objects:active` holds the id of the key used for new data;
//! `objects:key:<id>` holds a 32-byte master key. Retiring a key deletes it, after which data sealed
//! under it can no longer be opened.

use crate::crypto;
use crate::keystore::KeyStore;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::atrest::ObjectCipher;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const ACTIVE: &str = "objects:active";

fn key_name(id: &str) -> String {
    format!("objects:key:{id}")
}

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn err(c: ErrorCode, m: &str) -> JarvisError {
    JarvisError::new(c, m)
}

pub struct ObjectKeys {
    keys: Arc<dyn KeyStore>,
    cache: Mutex<HashMap<String, [u8; 32]>>,
}

impl ObjectKeys {
    /// Open the key ring, creating the first key when none exists.
    pub fn open(keys: Arc<dyn KeyStore>) -> Result<Self, JarvisError> {
        let ring = Self {
            keys,
            cache: Mutex::default(),
        };
        if ring.keys.get(ACTIVE).is_err() {
            let id = "k1";
            ring.keys.put(&key_name(id), &crypto::new_key())?;
            ring.keys.put(ACTIVE, id.as_bytes())?;
        }
        Ok(ring)
    }

    fn master(&self, id: &str) -> Result<[u8; 32], JarvisError> {
        let mut c = self
            .cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(k) = c.get(id) {
            return Ok(*k);
        }
        let raw = self.keys.get(&key_name(id)).map_err(|_| {
            err(
                ErrorCode::PermissionDenied,
                "the key for this data was retired or is unavailable",
            )
        })?;
        let k: [u8; 32] = raw.try_into().map_err(|_| {
            err(
                ErrorCode::InvalidArgument,
                "stored key has the wrong length",
            )
        })?;
        c.insert(id.into(), k);
        Ok(k)
    }

    fn sub(&self, id: &str, purpose: &str) -> Result<[u8; 32], JarvisError> {
        Ok(hmac_sha256(&self.master(id)?, purpose.as_bytes()))
    }

    /// Create the next key without using it yet; returns its id.
    pub fn create_next(&self) -> Result<String, JarvisError> {
        let cur = self.active();
        let n: u32 = cur.trim_start_matches('k').parse().unwrap_or(0);
        let id = format!("k{}", n + 1);
        self.keys.put(&key_name(&id), &crypto::new_key())?;
        Ok(id)
    }

    /// Start using `id` for new data. The previous key stays available until retired.
    pub fn activate(&self, id: &str) -> Result<(), JarvisError> {
        self.master(id)?;
        self.keys.put(ACTIVE, id.as_bytes())
    }

    /// Delete a key: whatever is still sealed under it becomes unreadable. The active key cannot be retired.
    pub fn retire(&self, id: &str) -> Result<(), JarvisError> {
        if id == self.active() {
            return Err(err(
                ErrorCode::InvalidArgument,
                "the active key cannot be retired",
            ));
        }
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(id);
        self.keys.delete(&key_name(id))
    }

    /// Rotate: new key becomes active, every object is re-sealed under it, then the old key is
    /// retired. If anything fails before the last step the old key is kept and the call can be repeated.
    pub fn rotate(&self, store: &jarvis_store::Store) -> Result<usize, JarvisError> {
        let old = self.active();
        let new = self.create_next()?;
        self.activate(&new)?;
        let n = store.reencrypt_to(&new)?;
        self.retire(&old)?;
        Ok(n)
    }
}

impl ObjectCipher for ObjectKeys {
    fn active(&self) -> String {
        self.keys
            .get(ACTIVE)
            .ok()
            .and_then(|v| String::from_utf8(v).ok())
            .unwrap_or_else(|| "k1".into())
    }

    fn seal(&self, key_id: &str, aad: &[u8], pt: &[u8]) -> Result<Vec<u8>, JarvisError> {
        crypto::seal(&self.sub(key_id, "enc")?, aad, pt)
    }

    fn open(&self, key_id: &str, aad: &[u8], blob: &[u8]) -> Result<Vec<u8>, JarvisError> {
        crypto::open(&self.sub(key_id, "enc")?, aad, blob)
    }

    fn blind(&self, key_id: &str, term: &str) -> Result<String, JarvisError> {
        Ok(hex(&hmac_sha256(
            &self.sub(key_id, "idx")?,
            term.as_bytes(),
        )))
    }

    fn hash(&self, key_id: &str, data: &[u8]) -> Result<String, JarvisError> {
        Ok(hex(&hmac_sha256(&self.sub(key_id, "hash")?, data)))
    }
}

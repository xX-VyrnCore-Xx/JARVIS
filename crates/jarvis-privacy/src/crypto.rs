//! Authenticated encryption with a vetted library (ChaCha20-Poly1305) for backups and sensitive data.
//! Blob layout: 12-byte random nonce || ciphertext+tag. The associated data binds context (format,
//! key id, schema version), so a blob cannot be replayed under another label.

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Nonce,
};
use jarvis_contracts::{ErrorCode, JarvisError};
use std::io::Read;

pub const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .expect("OS entropy source unavailable");
    b
}

pub fn new_key() -> [u8; KEY_LEN] {
    random_bytes::<KEY_LEN>()
}

fn cipher(key: &[u8]) -> Result<ChaCha20Poly1305, JarvisError> {
    ChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "key must be 32 bytes"))
}

fn nonce_of(n: &[u8]) -> Result<Nonce, JarvisError> {
    Nonce::try_from(n).map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "bad nonce length"))
}

pub fn seal(key: &[u8], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, JarvisError> {
    let c = cipher(key)?;
    let nonce = random_bytes::<NONCE_LEN>();
    let mut ct = c
        .encrypt(
            &nonce_of(&nonce)?,
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "encryption failed"))?;
    let mut out = nonce.to_vec();
    out.append(&mut ct);
    Ok(out)
}

pub fn open(key: &[u8], aad: &[u8], blob: &[u8]) -> Result<Vec<u8>, JarvisError> {
    let denied = || {
        JarvisError::new(
            ErrorCode::PermissionDenied,
            "decryption failed: wrong key or damaged data",
        )
    };
    if key.len() != KEY_LEN || blob.len() < NONCE_LEN + 16 {
        return Err(denied());
    }
    let (nonce, ct) = blob.split_at(NONCE_LEN);
    cipher(key)?
        .decrypt(&nonce_of(nonce)?, Payload { msg: ct, aad })
        .map_err(|_| denied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_ciphertext_hides_plaintext() {
        let key = new_key();
        let msg = b"plaintext marker 12345 plaintext marker";
        let blob = seal(&key, b"ctx", msg).unwrap();
        assert_eq!(open(&key, b"ctx", &blob).unwrap(), msg);
        assert!(
            !blob.windows(16).any(|w| msg.windows(16).any(|m| m == w)),
            "no plaintext run survives"
        );
        assert_ne!(
            seal(&key, b"ctx", msg).unwrap(),
            blob,
            "fresh nonce per seal"
        );
    }

    #[test]
    fn wrong_key_wrong_context_and_tampering_are_all_rejected() {
        let (key, other) = (new_key(), new_key());
        let blob = seal(&key, b"ctx", b"secret data").unwrap();
        assert_eq!(
            open(&other, b"ctx", &blob).unwrap_err().code,
            ErrorCode::PermissionDenied
        );
        assert!(open(&key, b"other-ctx", &blob).is_err());
        assert!(open(&[], b"ctx", &blob).is_err() && open(&key[..16], b"ctx", &blob).is_err());
        for i in [0, 5, 12, blob.len() / 2, blob.len() - 1] {
            let mut t = blob.clone();
            t[i] ^= 1;
            assert!(open(&key, b"ctx", &t).is_err(), "flip at {i}");
        }
        assert!(open(&key, b"ctx", &blob[..20]).is_err() && open(&key, b"ctx", &[]).is_err());
    }
}

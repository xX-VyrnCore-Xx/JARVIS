//! Release and plugin provenance with Ed25519 (REQ-SECURITY-004). Keys are generated from OS
//! entropy; private keys are only ever written to a 0600 file or the key store, never to Git.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use jarvis_contracts::{ErrorCode, JarvisError};
use std::io::Read;

fn bad(msg: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, msg)
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// A new signing key as (private seed hex, public key hex).
pub fn generate() -> (String, String) {
    let mut seed = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut seed))
        .expect("OS entropy source unavailable");
    let sk = SigningKey::from_bytes(&seed);
    (hex(&seed), hex(sk.verifying_key().as_bytes()))
}

pub fn public_of(seed_hex: &str) -> Result<String, JarvisError> {
    let seed: [u8; 32] = unhex(seed_hex)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| bad("invalid private key"))?;
    Ok(hex(SigningKey::from_bytes(&seed)
        .verifying_key()
        .as_bytes()))
}

pub fn sign(seed_hex: &str, message: &[u8]) -> Result<String, JarvisError> {
    let seed: [u8; 32] = unhex(seed_hex)
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| bad("invalid private key"))?;
    Ok(hex(&SigningKey::from_bytes(&seed).sign(message).to_bytes()))
}

/// `true` only for a valid signature by exactly this public key over exactly this message.
pub fn verify(public_hex: &str, message: &[u8], signature_hex: &str) -> bool {
    let Some(pk) = unhex(public_hex)
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
        .and_then(|b| VerifyingKey::from_bytes(&b).ok())
    else {
        return false;
    };
    let Some(sig) = unhex(signature_hex)
        .and_then(|v| <[u8; 64]>::try_from(v).ok())
        .map(|b| Signature::from_bytes(&b))
    else {
        return false;
    };
    pk.verify(message, &sig).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_round_trip_and_rejections() {
        let (sk, pk) = generate();
        assert_eq!(public_of(&sk).unwrap(), pk);
        let sig = sign(&sk, b"release manifest").unwrap();
        assert!(verify(&pk, b"release manifest", &sig));
        assert!(
            !verify(&pk, b"release manifest!", &sig),
            "message tampering"
        );
        let (_, other_pk) = generate();
        assert!(
            !verify(&other_pk, b"release manifest", &sig),
            "wrong signer"
        );
        let mut flipped = unhex(&sig).unwrap();
        flipped[3] ^= 1;
        assert!(!verify(&pk, b"release manifest", &hex(&flipped)));
        for junk in ["", "zz", "00", &"0".repeat(128)] {
            assert!(!verify(&pk, b"release manifest", junk), "{junk:.8}");
        }
        assert!(!verify("nothex", b"x", &sig) && !verify(&"0".repeat(64), b"x", &sig));
        assert!(sign("short", b"x").is_err());
    }
}

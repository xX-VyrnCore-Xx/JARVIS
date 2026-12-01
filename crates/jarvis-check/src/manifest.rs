//! Release integrity and provenance: SHA256SUMS over every file, a RELEASE version file, and an
//! optional Ed25519 signature over the sums. Verification rejects tampering; the UNSIGNED marker
//! keeps signing status explicit (REQ-BUILD-RELEASE-001/002, REQ-SECURITY-004).

use jarvis_security::provenance;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const SUMS: &str = "SHA256SUMS";
pub const SIG: &str = "SHA256SUMS.sig";
const UNSIGNED: &str = "UNSIGNED.txt";
pub const RELEASE: &str = "RELEASE";

fn hashes(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut m = BTreeMap::new();
    for e in fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
    {
        let name = e.file_name().to_string_lossy().to_string();
        if name == SUMS || name == SIG || !e.path().is_file() {
            continue;
        }
        let bytes = fs::read(e.path()).map_err(|e| e.to_string())?;
        m.insert(name, format!("{:x}", Sha256::digest(&bytes)));
    }
    Ok(m)
}

/// Write RELEASE, the signing marker, SHA256SUMS and (with a key file) the signature.
pub fn write(dir: &Path, version: &str, key_file: Option<&Path>) -> Result<usize, String> {
    if version.is_empty()
        || !version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return Err("invalid release version".into());
    }
    fs::write(dir.join(RELEASE), format!("version={version}\n")).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(dir.join(SIG));
    let _ = fs::remove_file(dir.join(UNSIGNED));
    let key = match key_file {
        Some(p) => Some(read_private_key(p)?),
        None => {
            fs::write(
                dir.join(UNSIGNED),
                "This build is UNSIGNED and NOT notarized. Do not distribute as a release.\n",
            )
            .map_err(|e| e.to_string())?;
            None
        }
    };
    let m = hashes(dir)?;
    let body: String = m.iter().map(|(k, v)| format!("{v}  {k}\n")).collect();
    fs::write(dir.join(SUMS), &body).map_err(|e| e.to_string())?;
    if let Some(k) = key {
        let pk = provenance::public_of(&k).map_err(|e| e.message)?;
        let sig = provenance::sign(&k, body.as_bytes()).map_err(|e| e.message)?;
        fs::write(dir.join(SIG), format!("pub={pk}\nsig={sig}\n")).map_err(|e| e.to_string())?;
    }
    Ok(m.len())
}

/// Private keys must be private files (0600 or tighter).
pub fn read_private_key(p: &Path) -> Result<String, String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(p)
        .map_err(|e| format!("{}: {e}", p.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{}: private key file must not be readable by group or others",
            p.display()
        ));
    }
    Ok(fs::read_to_string(p)
        .map_err(|e| e.to_string())?
        .trim()
        .to_string())
}

pub fn version(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join(RELEASE))
        .ok()?
        .lines()
        .find_map(|l| l.strip_prefix("version=").map(str::to_string))
}

/// Integrity check: every listed file present and unmodified, nothing extra, signing status explicit.
pub fn verify(dir: &Path) -> Vec<String> {
    let Ok(sums) = fs::read_to_string(dir.join(SUMS)) else {
        return vec!["SHA256SUMS missing".into()];
    };
    let expected: BTreeMap<String, String> = sums
        .lines()
        .filter_map(|l| l.split_once("  "))
        .map(|(h, n)| (n.to_string(), h.to_string()))
        .collect();
    let actual = match hashes(dir) {
        Ok(a) => a,
        Err(e) => return vec![e],
    };
    let mut errs = Vec::new();
    for (n, h) in &expected {
        match actual.get(n) {
            None => errs.push(format!("{n}: missing")),
            Some(a) if a != h => errs.push(format!("{n}: hash mismatch (tampered)")),
            _ => {}
        }
    }
    for n in actual.keys().filter(|n| !expected.contains_key(*n)) {
        errs.push(format!("{n}: unexpected file not in manifest"));
    }
    let signed = dir.join(SIG).exists();
    if !signed && !actual.contains_key(UNSIGNED) {
        errs.push("UNSIGNED.txt marker missing; signing status must be explicit".into());
    }
    if signed && actual.contains_key(UNSIGNED) {
        errs.push("release is both signed and marked UNSIGNED".into());
    }
    errs
}

/// The release must be signed by exactly `trusted_pub` over the current SHA256SUMS.
pub fn verify_signature(dir: &Path, trusted_pub: &str) -> Result<(), String> {
    let sums = fs::read(dir.join(SUMS)).map_err(|_| "SHA256SUMS missing".to_string())?;
    let sig = fs::read_to_string(dir.join(SIG)).map_err(|_| "release is not signed".to_string())?;
    let field = |k: &str| {
        sig.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .map(str::to_string)
    };
    let (pubkey, sigv) = (
        field("pub").ok_or("signature file lacks pub")?,
        field("sig").ok_or("signature file lacks sig")?,
    );
    if pubkey != trusted_pub {
        return Err("release is signed by an untrusted key".into());
    }
    if provenance::verify(trusted_pub, &sums, &sigv) {
        Ok(())
    } else {
        Err("release signature is invalid".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tmp;

    fn rel(content: &str) -> std::path::PathBuf {
        let d = tmp();
        fs::write(d.join("jarvis"), content).unwrap();
        d
    }

    fn keyfile(seed: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = tmp().join("release.key");
        fs::write(&p, seed).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        p
    }

    #[test]
    fn test_build_release_002_tamper_rejected() {
        let good = rel("binary-v1");
        write(&good, "1.0.0", None).unwrap();
        assert!(verify(&good).is_empty());
        let bad = rel("binary-v1");
        write(&bad, "1.0.0", None).unwrap();
        fs::write(bad.join("jarvis"), "binary-evil").unwrap();
        assert!(verify(&bad).iter().any(|e| e.contains("tampered")));
        fs::write(bad.join("extra"), "x").unwrap();
        assert!(verify(&bad).iter().any(|e| e.contains("unexpected")));
        assert!(verify(&good).is_empty());
    }

    #[test]
    fn test_build_release_001_signing_status_is_explicit() {
        let d = rel("b");
        write(&d, "1.0.0", None).unwrap();
        fs::remove_file(d.join(UNSIGNED)).unwrap();
        assert!(!verify(&d).is_empty());
        let (sk, _) = provenance::generate();
        let d = rel("b");
        write(&d, "1.0.0", Some(&keyfile(&sk))).unwrap();
        assert!(verify(&d).is_empty() && !d.join(UNSIGNED).exists());
        fs::write(d.join(UNSIGNED), "x").unwrap();
        assert!(!verify(&d).is_empty(), "cannot be both signed and UNSIGNED");
    }

    #[test]
    fn test_security_004_signature_binds_the_release_to_the_trusted_key() {
        let (sk, pk) = provenance::generate();
        let (_, other_pk) = provenance::generate();
        let d = rel("binary-v1");
        write(&d, "1.2.3", Some(&keyfile(&sk))).unwrap();
        assert_eq!(version(&d).as_deref(), Some("1.2.3"));
        verify_signature(&d, &pk).unwrap();
        assert!(verify_signature(&d, &other_pk)
            .unwrap_err()
            .contains("untrusted"));
        // Rewriting the sums after tampering (hashes consistent) still breaks the signature.
        fs::write(d.join("jarvis"), "evil").unwrap();
        let m = hashes(&d).unwrap();
        fs::write(
            d.join(SUMS),
            m.iter()
                .map(|(k, v)| format!("{v}  {k}\n"))
                .collect::<String>(),
        )
        .unwrap();
        assert!(verify(&d).is_empty(), "sums are self-consistent");
        assert!(verify_signature(&d, &pk).unwrap_err().contains("invalid"));
        // Unsigned release has no signature to verify.
        let u = rel("b");
        write(&u, "1.0.0", None).unwrap();
        assert!(verify_signature(&u, &pk).is_err());
    }

    #[test]
    fn private_key_files_must_be_private() {
        use std::os::unix::fs::PermissionsExt;
        let (sk, _) = provenance::generate();
        let p = keyfile(&sk);
        assert_eq!(read_private_key(&p).unwrap(), sk);
        fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_private_key(&p)
            .unwrap_err()
            .contains("must not be readable"));
        assert!(write(&rel("b"), "bad version!", None).is_err());
    }
}

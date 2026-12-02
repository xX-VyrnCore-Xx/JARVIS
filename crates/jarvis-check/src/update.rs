//! Quarantine-then-promote update (REQ-BUILD-RELEASE-002, REQ-SECURITY-004).
//! A candidate is verified at its source, copied into `<install>.quarantine`, verified again there,
//! and only then promoted; the previous version is kept as `<install>.prev`. Rejections leave the
//! installed version untouched and a payload-free reason under `<install>.rejected`.

use crate::manifest;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default)]
pub struct Policy {
    /// Public key (hex) whose signature is required.
    pub trust: Option<String>,
    /// Development escape hatch: accept an unsigned release (integrity only).
    pub allow_unsigned: bool,
}

fn sibling(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        if e.path().is_file() {
            fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn semver(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.split('.').map(|p| p.parse::<u64>().ok());
    let t = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(t)
}

fn check(dir: &Path, installed: Option<&str>, policy: &Policy) -> Vec<String> {
    let mut errs = manifest::verify(dir);
    if !errs.is_empty() {
        return errs;
    }
    match (&policy.trust, policy.allow_unsigned) {
        (Some(pk), _) => {
            if let Err(e) = manifest::verify_signature(dir, pk) {
                errs.push(e);
            }
        }
        (None, true) => {}
        (None, false) => errs.push(
            "no trust anchor: pass a trusted public key (or --allow-unsigned for development)"
                .into(),
        ),
    }
    let new = manifest::version(dir);
    match (new.as_deref().and_then(semver), installed.and_then(semver)) {
        (None, _) => errs.push("release has no valid MAJOR.MINOR.PATCH version".into()),
        (Some(n), Some(i)) if n <= i => errs.push(format!(
            "version {} does not increase over installed {}: rollback refused",
            new.unwrap_or_default(),
            installed.unwrap_or_default()
        )),
        _ => {}
    }
    errs
}

fn reject(install: &Path, errs: &[String]) {
    let dir = sibling(install, ".rejected");
    if fs::create_dir_all(&dir).is_ok() {
        let _ = fs::write(
            // Unique per rejection: two refusals in the same millisecond must not overwrite each other.
            dir.join(format!(
                "{}-{}-REASON",
                jarvis_contracts::now_unix_ms(),
                jarvis_contracts::new_uuid()
            )),
            errs.join("\n") + "\n",
        );
    }
}

pub fn apply(new_dir: &Path, install: &Path, policy: &Policy) -> Result<(), Vec<String>> {
    let installed = manifest::version(install);
    let errs = check(new_dir, installed.as_deref(), policy);
    if !errs.is_empty() {
        reject(install, &errs);
        return Err(errs);
    }
    let quarantine = sibling(install, ".quarantine");
    let prev = sibling(install, ".prev");
    let _ = fs::remove_dir_all(&quarantine);
    let io = |e: std::io::Error| vec![e.to_string()];
    copy_dir(new_dir, &quarantine).map_err(io)?;
    // Re-verify the quarantined copy so a change between check and copy cannot be installed.
    let errs = check(&quarantine, installed.as_deref(), policy);
    if !errs.is_empty() {
        let _ = fs::remove_dir_all(&quarantine);
        reject(install, &errs);
        return Err(errs);
    }
    if install.exists() {
        let _ = fs::remove_dir_all(&prev);
        fs::rename(install, &prev).map_err(io)?;
    }
    if let Err(e) = fs::rename(&quarantine, install) {
        if prev.exists() {
            let _ = fs::rename(&prev, install); // roll back
        }
        return Err(vec![e.to_string()]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tmp;
    use jarvis_security::provenance;
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;

    fn keyfile(seed: &str) -> PathBuf {
        let p = tmp().join("release.key");
        fs::write(&p, seed).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
        p
    }

    fn unsigned(content: &str, version: &str) -> PathBuf {
        let d = tmp();
        fs::write(d.join("jarvis"), content).unwrap();
        manifest::write(&d, version, None).unwrap();
        d
    }

    fn signed(content: &str, version: &str, sk: &str) -> PathBuf {
        let d = tmp();
        fs::write(d.join("jarvis"), content).unwrap();
        manifest::write(&d, version, Some(&keyfile(sk))).unwrap();
        d
    }

    fn dev() -> Policy {
        Policy {
            trust: None,
            allow_unsigned: true,
        }
    }

    #[test]
    fn test_build_release_002_tampered_update_rejected_previous_usable() {
        let root = tmp();
        let install = root.join("install");
        apply(&unsigned("v1", "1.0.0"), &install, &dev()).unwrap();
        assert!(manifest::verify(&install).is_empty());
        let bad = unsigned("v2", "2.0.0");
        fs::write(bad.join("jarvis"), "v2-evil").unwrap();
        assert!(apply(&bad, &install, &dev()).is_err());
        assert_eq!(fs::read_to_string(install.join("jarvis")).unwrap(), "v1");
        assert!(
            manifest::verify(&install).is_empty(),
            "installed version still usable"
        );
        assert!(!sibling(&install, ".quarantine").exists());
    }

    #[test]
    fn test_build_release_002_good_update_keeps_previous() {
        let root = tmp();
        let install = root.join("install");
        apply(&unsigned("v1", "1.0.0"), &install, &dev()).unwrap();
        apply(&unsigned("v2", "1.1.0"), &install, &dev()).unwrap();
        assert_eq!(fs::read_to_string(install.join("jarvis")).unwrap(), "v2");
        let prev = sibling(&install, ".prev");
        assert_eq!(fs::read_to_string(prev.join("jarvis")).unwrap(), "v1");
        assert!(manifest::verify(&prev).is_empty());
    }

    #[test]
    fn test_security_004_tampered_signed_update_is_rejected_and_audited_without_payload() {
        let (sk, pk) = provenance::generate();
        let root = tmp();
        let install = root.join("install");
        let policy = Policy {
            trust: Some(pk.clone()),
            allow_unsigned: false,
        };
        apply(&signed("v1", "1.0.0", &sk), &install, &policy).unwrap();
        // 1. binary swapped after signing
        let t = signed("v2", "1.1.0", &sk);
        fs::write(t.join("jarvis"), "TROJAN-PAYLOAD").unwrap();
        assert!(apply(&t, &install, &policy)
            .unwrap_err()
            .iter()
            .any(|e| e.contains("tampered")));
        // 2. binary swapped AND sums rewritten consistently: only the signature catches it
        let t = signed("v2", "1.1.0", &sk);
        fs::write(t.join("jarvis"), "TROJAN-PAYLOAD").unwrap();
        let h = format!("{:x}", sha2::Sha256::digest(b"TROJAN-PAYLOAD"));
        let sums = fs::read_to_string(t.join(manifest::SUMS)).unwrap();
        let old = sums
            .lines()
            .find(|l| l.ends_with("  jarvis"))
            .unwrap()
            .split("  ")
            .next()
            .unwrap()
            .to_string();
        fs::write(t.join(manifest::SUMS), sums.replace(&old, &h)).unwrap();
        assert!(apply(&t, &install, &policy)
            .unwrap_err()
            .iter()
            .any(|e| e.contains("signature is invalid")));
        // 3. signed by someone else
        let (other_sk, _) = provenance::generate();
        assert!(apply(&signed("v2", "1.1.0", &other_sk), &install, &policy)
            .unwrap_err()
            .iter()
            .any(|e| e.contains("untrusted")));
        // 4. unsigned release without the development flag
        assert!(apply(&unsigned("v2", "1.1.0"), &install, &policy).is_err());
        assert!(
            apply(&unsigned("v2", "1.1.0"), &install, &Policy::default())
                .unwrap_err()
                .iter()
                .any(|e| e.contains("no trust anchor"))
        );
        // The installed version is untouched and still verifies; rejections left payload-free reasons.
        assert_eq!(fs::read_to_string(install.join("jarvis")).unwrap(), "v1");
        assert!(
            manifest::verify(&install).is_empty()
                && manifest::verify_signature(&install, &pk).is_ok()
        );
        let reasons: Vec<_> = fs::read_dir(sibling(&install, ".rejected"))
            .unwrap()
            .flatten()
            .collect();
        assert!(reasons.len() >= 5);
        for r in reasons {
            assert!(
                !fs::read_to_string(r.path()).unwrap().contains("TROJAN"),
                "no payload in audit records"
            );
        }
        assert!(!sibling(&install, ".quarantine").exists());
        // A properly signed newer release is accepted.
        apply(&signed("v2", "1.1.0", &sk), &install, &policy).unwrap();
        assert_eq!(fs::read_to_string(install.join("jarvis")).unwrap(), "v2");
    }

    #[test]
    fn test_security_004_old_signed_releases_cannot_be_replayed_as_updates() {
        let (sk, pk) = provenance::generate();
        let install = tmp().join("install");
        let policy = Policy {
            trust: Some(pk),
            allow_unsigned: false,
        };
        apply(&signed("v2", "2.0.0", &sk), &install, &policy).unwrap();
        for v in ["1.9.9", "2.0.0"] {
            let e = apply(&signed("old", v, &sk), &install, &policy).unwrap_err();
            assert!(
                e.iter().any(|m| m.contains("rollback refused")),
                "{v}: {e:?}"
            );
        }
        assert_eq!(fs::read_to_string(install.join("jarvis")).unwrap(), "v2");
        assert!(apply(&signed("x", "not-a-version", &sk), &install, &policy).is_err());
    }
}

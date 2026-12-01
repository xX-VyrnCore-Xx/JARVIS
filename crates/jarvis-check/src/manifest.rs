//! Artifact integrity: SHA256SUMS + UNSIGNED marker. Verification rejects tampering.
//! M0 covers only manifest verification, not a real updater (see ADR-009 / EVIDENCE.md).

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const SUMS: &str = "SHA256SUMS";
const UNSIGNED: &str = "UNSIGNED.txt";

fn hashes(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    let mut m = BTreeMap::new();
    for e in fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
    {
        let name = e.file_name().to_string_lossy().to_string();
        if name == SUMS || !e.path().is_file() {
            continue;
        }
        let bytes = fs::read(e.path()).map_err(|e| e.to_string())?;
        m.insert(name, format!("{:x}", Sha256::digest(&bytes)));
    }
    Ok(m)
}

pub fn write(dir: &Path) -> Result<usize, String> {
    fs::write(
        dir.join(UNSIGNED),
        "This build is UNSIGNED and NOT notarized. Do not distribute as a release.\n",
    )
    .map_err(|e| e.to_string())?;
    let m = hashes(dir)?;
    let body: String = m.iter().map(|(k, v)| format!("{v}  {k}\n")).collect();
    fs::write(dir.join(SUMS), body).map_err(|e| e.to_string())?;
    Ok(m.len())
}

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
    if !actual.contains_key(UNSIGNED) {
        errs.push("UNSIGNED.txt marker missing; signing status must be explicit".into());
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tmp;

    #[test]
    fn test_build_release_002_tamper_rejected_original_still_verifies() {
        let good = tmp();
        write_file(&good, "jarvis", "binary-v1");
        write(&good).unwrap();
        assert!(verify(&good).is_empty());
        // "Previous version remains usable": a tampered copy is rejected, the original is untouched.
        let bad = tmp();
        write_file(&bad, "jarvis", "binary-v1");
        write(&bad).unwrap();
        write_file(&bad, "jarvis", "binary-evil");
        assert!(verify(&bad).iter().any(|e| e.contains("tampered")));
        write_file(&bad, "extra", "x");
        assert!(verify(&bad).iter().any(|e| e.contains("unexpected")));
        assert!(verify(&good).is_empty());
    }

    #[test]
    fn test_build_release_001_unsigned_marker_required() {
        let d = tmp();
        write_file(&d, "jarvis", "b");
        write(&d).unwrap();
        fs::remove_file(d.join(UNSIGNED)).unwrap();
        assert!(!verify(&d).is_empty());
    }

    fn write_file(d: &Path, n: &str, t: &str) {
        fs::write(d.join(n), t).unwrap();
    }
}

//! REQ-BUILD-RELEASE-002: verify-then-swap local update. A tampered candidate is rejected and the
//! installed version is left untouched; the previous version is kept as `<install>.prev`.
//! Integrity only: authenticity requires signing, which M0 builds do not have.

use crate::manifest;
use std::fs;
use std::path::{Path, PathBuf};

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

pub fn apply(new_dir: &Path, install: &Path) -> Result<(), Vec<String>> {
    let errs = manifest::verify(new_dir);
    if !errs.is_empty() {
        return Err(errs); // rejected before touching anything installed
    }
    let staging = sibling(install, ".staging");
    let prev = sibling(install, ".prev");
    let _ = fs::remove_dir_all(&staging);
    let io = |e: std::io::Error| vec![e.to_string()];
    copy_dir(new_dir, &staging).map_err(io)?;
    // Re-verify the staged copy so a race between check and copy cannot install bad bytes.
    let errs = manifest::verify(&staging);
    if !errs.is_empty() {
        let _ = fs::remove_dir_all(&staging);
        return Err(errs);
    }
    if install.exists() {
        let _ = fs::remove_dir_all(&prev);
        fs::rename(install, &prev).map_err(io)?;
    }
    if let Err(e) = fs::rename(&staging, install) {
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

    fn release(content: &str) -> PathBuf {
        let d = tmp();
        fs::write(d.join("jarvis"), content).unwrap();
        manifest::write(&d).unwrap();
        d
    }

    #[test]
    fn test_build_release_002_tampered_update_rejected_previous_usable() {
        let root = tmp();
        let install = root.join("install");
        apply(&release("v1"), &install).unwrap();
        assert!(manifest::verify(&install).is_empty());

        let bad = release("v2");
        fs::write(bad.join("jarvis"), "v2-evil").unwrap();
        assert!(apply(&bad, &install).is_err());
        assert_eq!(fs::read_to_string(install.join("jarvis")).unwrap(), "v1");
        assert!(
            manifest::verify(&install).is_empty(),
            "installed version still usable"
        );
        assert!(!sibling(&install, ".staging").exists());
    }

    #[test]
    fn test_build_release_002_good_update_keeps_previous() {
        let root = tmp();
        let install = root.join("install");
        apply(&release("v1"), &install).unwrap();
        apply(&release("v2"), &install).unwrap();
        assert_eq!(fs::read_to_string(install.join("jarvis")).unwrap(), "v2");
        let prev = sibling(&install, ".prev");
        assert_eq!(fs::read_to_string(prev.join("jarvis")).unwrap(), "v1");
        assert!(manifest::verify(&prev).is_empty());
    }
}

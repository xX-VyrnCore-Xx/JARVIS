//! REQ-DECISIONS-001: accepted ADRs are hash-locked; edits cannot be silent.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

fn accepted(root: &Path) -> Result<BTreeMap<String, String>, String> {
    let dir = root.join("docs/09-decisions");
    let mut m = BTreeMap::new();
    for e in fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
    {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.starts_with("ADR-") || !name.ends_with(".md") {
            continue;
        }
        let text = fs::read_to_string(e.path()).map_err(|e| e.to_string())?;
        if text.lines().any(|l| l.starts_with("Status: Accepted")) {
            m.insert(name, format!("{:x}", Sha256::digest(text.as_bytes())));
        }
    }
    Ok(m)
}

pub fn write_lock(root: &Path) -> Result<usize, String> {
    let m = accepted(root)?;
    let body: String = m.iter().map(|(k, v)| format!("{k} {v}\n")).collect();
    fs::write(root.join("docs/09-decisions/ADR.lock"), body).map_err(|e| e.to_string())?;
    Ok(m.len())
}

pub fn check(root: &Path) -> Vec<String> {
    let cur = match accepted(root) {
        Ok(m) => m,
        Err(e) => return vec![e],
    };
    let lock = fs::read_to_string(root.join("docs/09-decisions/ADR.lock")).unwrap_or_default();
    let locked: BTreeMap<&str, &str> = lock.lines().filter_map(|l| l.split_once(' ')).collect();
    let mut errs = Vec::new();
    for (name, hash) in &cur {
        match locked.get(name.as_str()) {
            None => errs.push(format!("{name}: accepted but not in ADR.lock (needs owner-approved lock update)")),
            Some(h) if h != hash => errs.push(format!(
                "{name}: accepted ADR modified; supersede with a new ADR or obtain owner approval and re-lock"
            )),
            _ => {}
        }
    }
    for name in locked.keys() {
        if !cur.contains_key(*name) {
            errs.push(format!("{name}: locked ADR removed or no longer Accepted"));
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn test_decisions_001_silent_edit_is_rejected() {
        let r = tmp();
        write(
            &r,
            "docs/09-decisions/ADR-001.md",
            "# A\nStatus: Accepted design baseline\nDecision: X\n",
        );
        write_lock(&r).unwrap();
        assert!(check(&r).is_empty());
        write(
            &r,
            "docs/09-decisions/ADR-001.md",
            "# A\nStatus: Accepted design baseline\nDecision: Y\n",
        );
        assert!(check(&r).iter().any(|e| e.contains("modified")));
        // Downgrading status to evade the lock is also caught.
        write(
            &r,
            "docs/09-decisions/ADR-001.md",
            "# A\nStatus: Proposed\n",
        );
        assert!(check(&r).iter().any(|e| e.contains("no longer Accepted")));
    }

    #[test]
    fn test_decisions_001_new_accepted_adr_needs_lock() {
        let r = tmp();
        write(&r, "docs/09-decisions/ADR-009.md", "Status: Accepted\n");
        assert!(check(&r).iter().any(|e| e.contains("not in ADR.lock")));
    }

    #[test]
    fn real_repository_adrs_locked() {
        assert_eq!(check(&repo_root()), Vec::<String>::new());
    }
}

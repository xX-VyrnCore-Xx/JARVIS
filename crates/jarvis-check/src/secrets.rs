//! REQ-DEVELOPMENT-002 / REQ-BUILD-RELEASE-003: dependency-free secret scanner.
//! Conservative high-signal patterns only; complements (does not replace) gitleaks.

use std::path::Path;
use std::process::Command;

fn run_ok(c: &mut Command) -> Option<Vec<u8>> {
    c.output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| o.stdout)
}

fn run_git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    run_ok(Command::new("git").arg("-C").arg(root).args(args))
}

/// Returns finding kinds (never the secret value itself).
pub fn scan_text(text: &str) -> Vec<&'static str> {
    let mut f = Vec::new();
    // Built at runtime so this source file never matches its own scanner.
    let (begin, key) = (
        ["-----", "BEGIN"].concat(),
        ["PRIVATE", " KEY-----"].concat(),
    );
    if text.contains(&begin) && text.contains(&key) {
        f.push("private key block");
    }
    let b = text.as_bytes();
    let is_tok = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
    let run_len = |from: usize| b[from..].iter().take_while(|&&c| is_tok(c)).count();
    let boundary = |at: usize| at == 0 || !b[at - 1].is_ascii_alphanumeric();
    let mut i = 0;
    while i < b.len() {
        if boundary(i) {
            let rest = &b[i..];
            if rest.starts_with(b"AKIA")
                && b.len() >= i + 20
                && b[i + 4..i + 20]
                    .iter()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            {
                f.push("aws access key id");
            }
            for p in [&b"ghp_"[..], b"gho_", b"ghs_", b"ghu_", b"github_pat_"] {
                if rest.starts_with(p) && run_len(i + p.len()) >= 30 {
                    f.push("github token");
                }
            }
            if rest.starts_with(b"sk-") && run_len(i + 3) >= 20 {
                f.push("api secret key (sk-)");
            }
            if rest.starts_with(b"AIza") && run_len(i + 4) >= 35 {
                f.push("google api key");
            }
            if rest.starts_with(b"xox")
                && b.get(i + 4) == Some(&b'-')
                && matches!(b.get(i + 3), Some(b'b' | b'p' | b'a' | b's'))
                && run_len(i + 5) >= 10
            {
                f.push("slack token");
            }
        }
        i += 1;
    }
    f.sort_unstable();
    f.dedup();
    f
}

/// Scan every file under a release directory (binary files are scanned lossily).
pub fn check_dir(dir: &Path) -> Vec<String> {
    let mut errs = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return vec![format!("cannot read {}", dir.display())];
    };
    for e in rd.flatten().filter(|e| e.path().is_file()) {
        let bytes = std::fs::read(e.path()).unwrap_or_default();
        for k in scan_text(&String::from_utf8_lossy(&bytes)) {
            errs.push(format!("{}: {k}", e.file_name().to_string_lossy()));
        }
    }
    errs
}

/// Files that must never be committed (REQ-DATA-001: no database or logs in Git; no weights/secrets).
pub fn forbidden_file(rel: &str) -> bool {
    let l = rel.to_lowercase();
    [
        ".db",
        ".sqlite",
        ".sqlite3",
        ".db-wal",
        ".db-shm",
        ".gguf",
        ".safetensors",
        ".log",
        ".pem",
        ".key",
    ]
    .iter()
    .any(|e| l.ends_with(e))
        || l.rsplit('/')
            .next()
            .is_some_and(|n| n == ".env" || n.starts_with(".env."))
}

pub fn check(root: &Path, history: bool) -> Vec<String> {
    let mut errs = Vec::new();
    if history {
        match run_git(root, &["log", "--all", "-p", "--no-color"]) {
            Some(out) => {
                for k in scan_text(&String::from_utf8_lossy(&out)) {
                    errs.push(format!("git history: {k}"));
                }
            }
            None => errs.push("cannot read git history".into()),
        }
        return errs;
    }
    let Some(list) = run_git(root, &["ls-files", "-co", "--exclude-standard", "-z"]) else {
        return vec!["git ls-files failed (not a git checkout?)".into()];
    };
    for rel in list.split(|&c| c == 0).filter(|s| !s.is_empty()) {
        let rel = String::from_utf8_lossy(rel).to_string();
        if forbidden_file(&rel) {
            errs.push(format!(
                "{rel}: forbidden file type (database, log, weights or key material)"
            ));
        }
        if let Ok(text) = std::fs::read_to_string(root.join(&rel)) {
            for k in scan_text(&text) {
                errs.push(format!("{rel}: {k}"));
            }
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;

    // Patterns are assembled at runtime so this file never contains a literal match.
    #[test]
    fn test_development_002_detects_known_secret_shapes() {
        let aws = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
        let gh = format!("{}{}", "ghp_", "a".repeat(36));
        let sk = format!("key={}{}", "sk-", "x".repeat(24));
        let pk = ["-----", "BEGIN RSA ", "PRIVATE", " KEY-----"].concat();
        assert!(scan_text(&aws).contains(&"aws access key id"));
        assert!(scan_text(&gh).contains(&"github token"));
        assert!(scan_text(&sk).contains(&"api secret key (sk-)"));
        assert!(scan_text(&pk).contains(&"private key block"));
    }

    #[test]
    fn test_build_release_003_release_contents_scanned() {
        let d = crate::testutil::tmp();
        std::fs::write(
            d.join("a.bin"),
            [
                b"\0\x01".as_slice(),
                format!("{}{}", "ghp_", "b".repeat(36)).as_bytes(),
            ]
            .concat(),
        )
        .unwrap();
        assert!(check_dir(&d).iter().any(|e| e.contains("github token")));
        let clean = crate::testutil::tmp();
        std::fs::write(clean.join("a.bin"), b"\0\x01ok").unwrap();
        assert!(check_dir(&clean).is_empty());
    }

    #[test]
    fn test_data_001_databases_logs_and_weights_are_forbidden() {
        for f in [
            "a/jarvis.db",
            "x.sqlite3",
            "m.gguf",
            "run.log",
            ".env",
            "c/.env.local",
            "k.pem",
        ] {
            assert!(forbidden_file(f), "{f}");
        }
        for f in ["src/db.rs", "docs/log.md", "environment.md"] {
            assert!(!forbidden_file(f), "{f}");
        }
    }

    #[test]
    fn benign_text_is_clean() {
        assert!(scan_text("task-list sk-short AKIA123 ghp_short normal prose").is_empty());
    }

    #[test]
    fn real_repository_has_no_secrets() {
        assert_eq!(
            check(&crate::testutil::repo_root(), false),
            Vec::<String>::new()
        );
    }
}

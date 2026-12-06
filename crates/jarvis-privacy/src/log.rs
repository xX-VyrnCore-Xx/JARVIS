//! Redacting log (REQ-PRIVACY-001, REQ-SECURITY-004): every line passes through the classifier
//! before it is written; the file is private (0600) and control characters cannot forge lines.

use crate::classify::Classifier;
use std::fs::{File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct RedactingLog {
    file: Mutex<File>,
    classifier: Arc<Classifier>,
}

impl RedactingLog {
    pub fn open(path: &Path, classifier: Arc<Classifier>) -> std::io::Result<Self> {
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        // Owner-only on Unix. Elsewhere the file keeps the folder's access rules (on Windows, the
        // user profile's); tightening them is a separate step listed in docs/06-platforms/WINDOWS.md.
        #[cfg(unix)]
        opts.mode(0o600);
        let file = opts.open(path)?;
        Ok(Self {
            file: Mutex::new(file),
            classifier,
        })
    }

    pub fn log(&self, level: &str, msg: &str) {
        let (clean, _) = self.classifier.redact(msg);
        let clean: String = clean
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect();
        let level: String = level
            .chars()
            .filter(char::is_ascii_alphabetic)
            .take(8)
            .collect();
        if let Ok(mut f) = self.file.lock() {
            let _ = writeln!(f, "{} {level} {clean}", jarvis_contracts::now_unix_ms());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn test_privacy_001_logs_never_contain_the_canary_and_cannot_be_forged() {
        let mut c = Classifier::default();
        let canary = format!("canary-{}", "7f3a9c1e5b2d");
        c.register_canary(&canary);
        let path = std::env::temp_dir().join(format!("jpriv-{}-log.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let log = RedactingLog::open(&path, Arc::new(c)).unwrap();
        log.log("info", &format!("user pasted {canary} into chat"));
        log.log("warn", "line one\nFORGED 0 error root logged in");
        log.log("INFO\n", "x");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&canary), "{text}");
        assert!(text.contains("[REDACTED:registered secret]"));
        assert_eq!(
            text.lines().count(),
            3,
            "newlines in messages must not create log lines"
        );
        #[cfg(unix)]
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn a_provider_key_that_reaches_the_log_is_redacted_by_its_shape() {
        let path = std::env::temp_dir().join(format!("jpriv-{}-shape.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let log = RedactingLog::open(&path, Arc::new(Classifier::default())).unwrap();
        let nv = format!("{}{}", "nvapi-", "Qz8_".repeat(12));
        log.log(
            "warn",
            &format!("request failed: Authorization: Bearer {nv}"),
        );
        log.log("warn", &format!("url had key={nv}"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(&nv[6..]), "{text}");
        assert_eq!(text.lines().count(), 2);
    }
}

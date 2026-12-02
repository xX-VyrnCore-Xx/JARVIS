//! Owner notifications outside the program (REQ-RECOVERY-001): a macOS notification for incidents and
//! for things waiting on the owner. The text is built by the core from fixed templates plus names, and
//! is passed to `osascript` as separate *arguments* to a constant script, never spliced into it, so
//! a hostile file or tool name cannot become AppleScript. A burst of notices is cut off so a loop
//! cannot flood the screen; the durable record and the snapshot stay complete.

use crate::recovery::{Incident, Notice, Notifier};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The script never changes; the title and text arrive as `argv`.
pub const SCRIPT: &str =
    "on run argv\\ndisplay notification (item 1 of argv) with title (item 2 of argv)\\nend run";

/// Runs `osascript` (or a stand-in). Returns whether it succeeded.
pub type Runner = dyn Fn(&[String]) -> bool + Send + Sync;

pub struct OsNotifier {
    run: Arc<Runner>,
    window: Mutex<Vec<Instant>>,
    per_minute: usize,
}

fn clean(s: &str, max: usize) -> String {
    s.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

impl OsNotifier {
    /// Real notifications through `/usr/bin/osascript`.
    pub fn system() -> Self {
        Self::with_runner(Arc::new(|args: &[String]| {
            std::process::Command::new("/usr/bin/osascript")
                .args(args)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        }))
    }

    pub fn with_runner(run: Arc<Runner>) -> Self {
        Self {
            run,
            window: Mutex::new(vec![]),
            per_minute: 5,
        }
    }

    fn allowed(&self) -> bool {
        let mut w = self
            .window
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        w.retain(|t| now.duration_since(*t) < Duration::from_secs(60));
        if w.len() >= self.per_minute {
            return false;
        }
        w.push(now);
        true
    }

    fn show(&self, title: &str, text: &str) -> Result<(), String> {
        if !self.allowed() {
            return Err("notification rate limit reached".into());
        }
        let args = vec![
            "-e".to_string(),
            SCRIPT.replace("\\n", "\n"),
            "--".to_string(),
            clean(text, 140),
            clean(title, 40),
        ];
        if (self.run)(&args) {
            Ok(())
        } else {
            Err("the notification could not be shown".into())
        }
    }
}

impl Notifier for OsNotifier {
    fn channel(&self) -> &str {
        "os"
    }

    fn notify(&self, incident: &Incident) -> Result<(), String> {
        // The kind is a short code chosen by the core; the detail may hold paths and is not shown.
        self.show(
            "JARVIS",
            &format!("Incident: {}", clean(&incident.kind, 60)),
        )
    }

    fn notice(&self, n: &Notice) -> Result<(), String> {
        self.show("JARVIS", &n.text)
    }
}

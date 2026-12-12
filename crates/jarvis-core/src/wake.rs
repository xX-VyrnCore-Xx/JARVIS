//! The experimental wake word (ADR-025). A helper program listens to the microphone and recognises speech
//! on this Mac only; each time someone says "Jarvis ...", it prints `HEARD <words after the wake word>`.
//! This module starts the helper only while the owner has the wake word switched on (`set.voice`), stops
//! it when it is switched off, and turns each line into a conversation turn in the project "Voice".
//! The helper's output is untrusted text: it is cut to one turn, stripped of control characters and goes
//! through the same path as typed text (secret check, no tool or action is run from it).

use crate::converse::MAX_TURN;
use crate::Core;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const PROJECT: &str = "Voice";

/// What the wake word is doing in this process: 0 = no helper is bundled, 1 = a helper exists and is not
/// running, 2 = the helper is running and listening. The Control Center shows it, so a switch that cannot
/// do anything says so instead of looking broken.
static STATE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// `(helper_bundled, listening_now)`.
pub fn wake_state() -> (bool, bool) {
    let s = STATE.load(Ordering::SeqCst);
    (s >= 1, s == 2)
}
const POLL: Duration = Duration::from_millis(300);
/// After JARVIS stops speaking, what the microphone still hears is its own voice fading out: ignored for this long.
const ECHO_GUARD: Duration = Duration::from_millis(2_500);

/// What the helper said, as a clean turn, or `None` when the line is not a `HEARD` line or is empty.
pub fn parse_heard(line: &str) -> Option<String> {
    let rest = line.strip_prefix("HEARD ")?;
    let clean: String = rest
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TURN)
        .collect();
    let clean = clean.trim().to_string();
    (!clean.is_empty()).then_some(clean)
}

/// Words a recogniser produces from breath, a cough or hesitation. A turn made only of these is not a request.
const FILLERS: &[&str] = &[
    "uh", "um", "uhm", "hmm", "mm", "mmm", "ah", "eh", "ehm", "ehh", "oh", "er", "erm",
];

/// The same sentence heard again inside this window is the recogniser repeating itself (a partial result and
/// then the final one), not the owner asking twice.
const REPEAT_WINDOW: Duration = Duration::from_secs(4);

/// Decides which heard turns are worth answering. Pure apart from the clock it is given, so it is tested
/// without a microphone: it drops turns that are only fillers or punctuation, and a turn that repeats the
/// previous one inside `REPEAT_WINDOW`.
#[derive(Default)]
pub struct TurnFilter {
    last: Option<(String, std::time::Instant)>,
}

fn words_of(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|w| {
            w.trim_matches(|c: char| !c.is_alphanumeric())
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

impl TurnFilter {
    pub fn accept(&mut self, text: &str, now: std::time::Instant) -> bool {
        let words = words_of(text);
        if words.is_empty() || words.iter().all(|w| FILLERS.contains(&w.as_str())) {
            return false;
        }
        let key = words.join(" ");
        if let Some((prev, at)) = &self.last {
            if *prev == key && now.saturating_duration_since(*at) < REPEAT_WINDOW {
                return false;
            }
        }
        self.last = Some((key, now));
        true
    }
}

/// Stops the manager thread and the helper when dropped.
pub struct WakeGuard(Arc<AtomicBool>);
impl Drop for WakeGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Core {
    fn voice_project(&self) -> Option<String> {
        let list = self.list_projects().ok()?;
        let found = list
            .as_array()?
            .iter()
            .find(|p| p["name"] == PROJECT)
            .and_then(|p| p["id"].as_str().map(str::to_string));
        found.or_else(|| self.create_project(PROJECT).ok())
    }

    /// Run the wake-word manager for as long as the returned guard lives. `helper` is the program to start.
    pub fn run_wake(self: &Arc<Self>, helper: PathBuf) -> WakeGuard {
        let stop = Arc::new(AtomicBool::new(false));
        let (core, flag) = (self.clone(), stop.clone());
        STATE.store(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let mut child: Option<Child> = None;
            let mut turns: Option<std::sync::mpsc::Receiver<String>> = None;
            let mut quiet_until = std::time::Instant::now();
            let mut filter = TurnFilter::default();
            while !flag.load(Ordering::SeqCst) {
                let on = core.voice_settings().wake_enabled;
                STATE.store(if child.is_some() { 2 } else { 1 }, Ordering::SeqCst);
                if !on {
                    if let Some(mut c) = child.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                    turns = None;
                } else {
                    if let Some(c) = child.as_mut() {
                        if matches!(c.try_wait(), Ok(Some(_))) {
                            child = None; // it ended (for example, permission refused)
                            turns = None;
                            std::thread::sleep(Duration::from_secs(5)); // do not respawn in a tight loop
                            continue;
                        }
                    }
                    if child.is_none() {
                        if let Some((c, rx)) = start_helper(&helper) {
                            child = Some(c);
                            turns = Some(rx);
                        } else {
                            std::thread::sleep(Duration::from_secs(5));
                            continue;
                        }
                    }
                    if let Some(rx) = &turns {
                        // JARVIS must not answer its own voice: while it speaks, and just after, lines are dropped.
                        if core.speaking() {
                            quiet_until = std::time::Instant::now() + ECHO_GUARD;
                        }
                        while let Ok(text) = rx.try_recv() {
                            if core.thinking() || std::time::Instant::now() < quiet_until {
                                continue; // one answer at a time
                            }
                            if !filter.accept(&text, std::time::Instant::now()) {
                                continue; // a filler sound, or the recogniser repeating itself
                            }
                            if let Some(project) = core.voice_project() {
                                let _ = core.converse(&project, None, &text, true);
                            }
                        }
                    }
                }
                std::thread::sleep(POLL);
            }
            if let Some(mut c) = child {
                let _ = c.kill();
                let _ = c.wait();
            }
        });
        WakeGuard(stop)
    }
}

fn start_helper(path: &Path) -> Option<(Child, std::sync::mpsc::Receiver<String>)> {
    let mut child = Command::new(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(t) = parse_heard(&line) {
                if tx.send(t).is_err() {
                    break;
                }
            }
        }
    });
    Some((child, rx))
}

#[cfg(test)]
mod tests {
    use super::{parse_heard, wake_state, TurnFilter};
    use std::time::{Duration, Instant};

    #[test]
    fn without_a_helper_the_wake_word_reports_that_it_cannot_listen() {
        assert_eq!(wake_state(), (false, false));
    }

    #[test]
    fn fillers_and_repeats_are_not_requests_but_a_later_repeat_is() {
        let mut f = TurnFilter::default();
        let t0 = Instant::now();
        for noise in ["uh", "Ehm...", "hmm, mm", "  ", "?!"] {
            assert!(!f.accept(noise, t0), "{noise:?}");
        }
        assert!(f.accept("what time is it", t0));
        // The recogniser repeating itself (case and punctuation differ): dropped.
        assert!(!f.accept("What time is it?", t0 + Duration::from_secs(1)));
        // A different request goes through, and a filler inside a real request does not make it noise.
        assert!(f.accept("uh set a timer", t0 + Duration::from_secs(2)));
        // The owner asking the same thing again later is a real second request.
        assert!(f.accept("set a timer", t0 + Duration::from_secs(10)));
    }

    #[test]
    fn only_heard_lines_become_turns_and_they_are_cleaned() {
        assert_eq!(
            parse_heard("HEARD what time is it"),
            Some("what time is it".into())
        );
        assert_eq!(
            parse_heard("HEARD  \u{7}hi\u{1b}[0m there "),
            Some("hi[0m there".into())
        );
        for bad in ["", "HEARD", "HEARD    ", "hello", "ERROR HEARD x", "HEARDx"] {
            assert_eq!(parse_heard(bad), None, "{bad:?}");
        }
        assert_eq!(
            parse_heard(&format!("HEARD {}", "a".repeat(9_000)))
                .unwrap()
                .chars()
                .count(),
            4_000
        );
    }
}

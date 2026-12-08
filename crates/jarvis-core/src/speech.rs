//! Voice output (REQ-VOICE-002): speaking with a local system voice that works offline, an optional
//! cloud voice that is used only when the owner allowed it and only through the egress policy, voice
//! parameters the owner can set, a bounded queue, interruption, and a caption for everything spoken.
//!
//! The engines are traits. [`SystemSay`] drives the macOS `say` command (local, no download, no
//! network); a cloud engine is any [`Synth`] a caller provides, and no live cloud adapter exists yet.
//! The text that is spoken goes to the caption channel and to the engine, never to the event log,
//! which is not encrypted and only records that something was said and how long it was.

use crate::voice::Playback;
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::classify::Class;
use jarvis_privacy::egress::{record_transfer, Destination, Egress};
use serde_json::json;
use std::collections::VecDeque;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const MAX_TEXT: usize = 4_000;
pub const MAX_QUEUE: usize = 8;

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

/// How a sentence is spoken. `pitch` and `expressivity` are 0 to 100.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceParams {
    pub voice: Option<String>,
    pub rate_wpm: u32,
    pub pitch: u8,
    pub expressivity: u8,
}

impl Default for VoiceParams {
    fn default() -> Self {
        VoiceParams {
            voice: None,
            rate_wpm: 175,
            pitch: 50,
            expressivity: 50,
        }
    }
}

impl VoiceParams {
    pub fn validate(&self) -> Result<(), JarvisError> {
        if let Some(v) = &self.voice {
            if v.is_empty()
                || v.len() > 64
                || !v
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ()._-".contains(c))
            {
                return Err(bad(
                    "a voice name is 1-64 letters, digits, spaces and ()._-",
                ));
            }
        }
        if !(80..=400).contains(&self.rate_wpm) {
            return Err(bad("the rate is 80 to 400 words per minute"));
        }
        if self.pitch > 100 || self.expressivity > 100 {
            return Err(bad("pitch and expressivity are 0 to 100"));
        }
        Ok(())
    }
}

/// Text is spoken as given, so it must be plain text of reasonable size.
pub fn check_text(t: &str) -> Result<(), JarvisError> {
    if t.trim().is_empty() || t.len() > MAX_TEXT || t.chars().any(|c| c.is_control() && c != '\n') {
        return Err(bad(
            "speech is 1 to 4000 characters of text without control characters",
        ));
    }
    Ok(())
}

/// One utterance being spoken.
pub trait Utterance: Send {
    fn is_playing(&mut self) -> bool;
    fn stop(&mut self);
}

pub trait Synth: Send + Sync {
    fn name(&self) -> &str;
    fn start(&self, text: &str, p: &VoiceParams) -> Result<Box<dyn Utterance>, JarvisError>;
}

/// The macOS `say` command: a local voice, no download, no network. With `render_to` it writes the
/// speech to a file instead of the speakers (for tests and for captions of long text).
pub struct SystemSay {
    pub render_to: Option<PathBuf>,
}

/// Embedded speech commands (`[[rate 500]]`) in the text would let the text change the voice, so the
/// opening brackets are separated.
pub fn neutralize(text: &str) -> String {
    text.replace("[[", "[ [")
}

/// Parse the lines of `say -v ?` ("Alice   it_IT   # Ciao!") into (name, language); other lines are skipped.
pub fn parse_voices(listing: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in listing.lines() {
        let head = line.split('#').next().unwrap_or("").trim_end();
        let Some(split) = head.rfind(char::is_whitespace) else {
            continue;
        };
        let (name, lang) = (head[..split].trim(), head[split..].trim());
        let mut parts = lang.split(['_', '-']);
        let first = parts.next().unwrap_or("");
        let lang_ok = (2..=3).contains(&first.len())
            && first.chars().all(|c| c.is_ascii_lowercase())
            && parts.all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_alphanumeric()));
        if !name.is_empty() && lang_ok && name.chars().all(|c| !c.is_control()) {
            out.push((name.to_string(), lang.to_string()));
        }
    }
    out
}

/// The voices the system can speak with (macOS only; empty elsewhere or when the tool is missing).
pub fn system_voices() -> Vec<(String, String)> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(o) = std::process::Command::new("say").args(["-v", "?"]).output() {
            return parse_voices(&String::from_utf8_lossy(&o.stdout));
        }
    }
    Vec::new()
}

/// What is read aloud is not what is written: markdown marks, links and code are not pronounced, and a
/// pause is made between lines. Nothing is added, so the spoken words are always words of the text.
pub fn speakable(text: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut in_code = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_code = !in_code;
            if in_code {
                parts.push("Code omitted.".to_string());
            }
            continue;
        }
        if in_code || t.is_empty() {
            continue;
        }
        let t = t.trim_start_matches(['#', '>']).trim_start();
        let t = t
            .strip_prefix("- ")
            .or_else(|| t.strip_prefix("* "))
            .unwrap_or(t);
        let words: Vec<String> = t
            .split_whitespace()
            .map(|w| {
                if w.starts_with("http://") || w.starts_with("https://") {
                    "link".to_string()
                } else {
                    w.chars()
                        .filter(|c| !matches!(c, '*' | '_' | '`' | '~' | '|'))
                        .collect()
                }
            })
            .filter(|w| !w.is_empty())
            .collect();
        if !words.is_empty() {
            parts.push(words.join(" "));
        }
    }
    if parts.is_empty() {
        return text.trim().to_string();
    }
    // A pause between lines: a full stop where the line has none. The last line is left as written.
    let last = parts.len() - 1;
    for p in parts.iter_mut().take(last) {
        if !p.ends_with(['.', '!', '?', ':', ';']) {
            p.push('.');
        }
    }
    parts.join(" ")
}

struct Process(Child);

impl Utterance for Process {
    fn is_playing(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
    fn stop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Synth for SystemSay {
    fn name(&self) -> &str {
        "system"
    }

    fn start(&self, text: &str, p: &VoiceParams) -> Result<Box<dyn Utterance>, JarvisError> {
        p.validate()?;
        check_text(text)?;
        let mut cmd = Command::new("/usr/bin/say");
        if let Some(v) = &p.voice {
            cmd.args(["-v", v]);
        }
        cmd.args(["-r", &p.rate_wpm.to_string()]);
        if let Some(f) = &self.render_to {
            cmd.arg("-o").arg(f);
        }
        // The text goes through stdin, so nothing in it can be read as an option.
        cmd.args(["-f", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().map_err(|_| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "the system voice is not available",
            )
        })?;
        // Pitch base and modulation are part of the same text stream, in the voice's own commands.
        let spoken = format!(
            "[[pbas {}]] [[pmod {}]] {}",
            20 + u32::from(p.pitch) * 60 / 100,
            p.expressivity,
            neutralize(text)
        );
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(spoken.as_bytes());
        }
        Ok(Box::new(Process(child)))
    }
}

// ---- settings ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeechSettings {
    pub params: VoiceParams,
    pub cloud_fallback: bool,
}

impl Core {
    pub fn speech_settings(&self) -> SpeechSettings {
        self.store()
            .read(|c| {
                c.query_row(
                    "SELECT tts_voice, tts_rate, tts_pitch, tts_expressivity, cloud_fallback FROM voice_settings WHERE id=1",
                    [],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?, r.get::<_, i64>(4)?)),
                )
            })
            .map_or(SpeechSettings { params: VoiceParams::default(), cloud_fallback: false }, |(v, r, p, e, c)| SpeechSettings {
                params: VoiceParams { voice: v, rate_wpm: r as u32, pitch: p as u8, expressivity: e as u8 },
                cloud_fallback: c == 1,
            })
    }

    /// Owner action. `voice` of `Some("")` returns to the system default voice.
    pub fn set_speech_settings(
        &self,
        voice: Option<&str>,
        rate: Option<u32>,
        pitch: Option<u8>,
        expressivity: Option<u8>,
        cloud: Option<bool>,
    ) -> Result<(), JarvisError> {
        let cur = self.speech_settings();
        let next = VoiceParams {
            voice: match voice {
                Some("") => None,
                Some(v) => Some(v.to_string()),
                None => cur.params.voice.clone(),
            },
            rate_wpm: rate.unwrap_or(cur.params.rate_wpm),
            pitch: pitch.unwrap_or(cur.params.pitch),
            expressivity: expressivity.unwrap_or(cur.params.expressivity),
        };
        next.validate()?;
        let cloud = cloud.unwrap_or(cur.cloud_fallback);
        self.store().write(|tx| {
            tx.execute(
                "UPDATE voice_settings SET tts_voice=?1, tts_rate=?2, tts_pitch=?3, tts_expressivity=?4, cloud_fallback=?5 WHERE id=1",
                (&next.voice, next.rate_wpm, next.pitch, next.expressivity, i64::from(cloud)),
            )?;
            jarvis_store::events::publish_in(tx, "voice", "voice.output_settings", json!({"cloud_fallback": cloud}).to_string().as_bytes())?;
            Ok(())
        })
    }
}

// ---- the speaker ----

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum SpeechEvent {
    /// Everything that is spoken is also shown: sent when speaking starts (or would have started).
    Caption(String),
    Started(String),
    Finished,
    /// Interrupted; the queue is gone.
    Stopped,
    Failed(String),
}

struct State {
    queue: VecDeque<String>,
    current: Option<Box<dyn Utterance>>,
    /// Bumped by every stop, so a sentence that was being started when the stop came is dropped.
    epoch: u64,
}

pub struct Speech {
    core: Arc<Core>,
    st: Arc<Mutex<State>>,
    rx: Mutex<Receiver<SpeechEvent>>,
    tx: Sender<SpeechEvent>,
    quit: Arc<AtomicBool>,
    handle: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Speech {
    /// `cloud` is used only if the owner turned the fallback on and the local voice failed.
    pub fn new(core: Arc<Core>, local: Arc<dyn Synth>, cloud: Option<Arc<dyn Synth>>) -> Self {
        let core_for_struct = core.clone();
        let st = Arc::new(Mutex::new(State {
            queue: VecDeque::new(),
            current: None,
            epoch: 0,
        }));
        let (tx, rx) = channel();
        let quit = Arc::new(AtomicBool::new(false));
        let (st2, tx2, q2) = (st.clone(), tx.clone(), quit.clone());
        let handle = std::thread::spawn(move || {
            while !q2.load(Ordering::SeqCst) {
                work(&core, &st2, &tx2, local.as_ref(), cloud.as_deref());
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        Speech {
            core: core_for_struct,
            st,
            rx: Mutex::new(rx),
            tx,
            quit,
            handle: Mutex::new(Some(handle)),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Queue a sentence. Refused when the text is not plain text or the queue is full.
    pub fn speak(&self, text: &str) -> Result<(), JarvisError> {
        check_text(text)?;
        let text = speakable(text);
        let mut s = self.state();
        if s.queue.len() >= MAX_QUEUE {
            return Err(JarvisError::new(
                ErrorCode::ResourceExhausted,
                "too much is waiting to be spoken",
            ));
        }
        s.queue.push_back(text);
        Ok(())
    }

    pub fn next_event(&self, wait: Duration) -> Option<SpeechEvent> {
        self.rx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recv_timeout(wait)
            .ok()
    }

    pub fn pending(&self) -> usize {
        self.state().queue.len()
    }
}

impl Playback for Speech {
    fn is_playing(&self) -> bool {
        let mut s = self.state();
        let queued = !s.queue.is_empty();
        queued || s.current.as_mut().is_some_and(|c| c.is_playing())
    }

    /// Stop now and forget what was waiting.
    fn stop(&self) {
        let (was, queued) = {
            let mut s = self.state();
            let queued = !s.queue.is_empty();
            s.queue.clear();
            s.epoch += 1;
            let was = s.current.take();
            (was, queued)
        };
        let had = was.is_some() || queued;
        self.core.set_speaking(false);
        if had {
            self.core.speech_note("speech.stopped");
        }
        if let Some(mut u) = was {
            u.stop();
        }
        if had {
            let _ = self.tx.send(SpeechEvent::Stopped);
        }
    }
}

impl Drop for Speech {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        if let Some(h) = self
            .handle
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = h.join();
        }
        Playback::stop(self);
    }
}

fn work(
    core: &Core,
    st: &Mutex<State>,
    tx: &Sender<SpeechEvent>,
    local: &dyn Synth,
    cloud: Option<&dyn Synth>,
) {
    let (next, epoch) = {
        let mut s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let done = match s.current.as_mut() {
            Some(c) => !c.is_playing(),
            None => false,
        };
        if done {
            s.current = None;
            core.set_speaking(false);
            core.speech_note("speech.finished");
            let _ = tx.send(SpeechEvent::Finished);
        }
        if s.current.is_some() {
            return;
        }
        match s.queue.pop_front() {
            Some(t) => (t, s.epoch),
            None => return,
        }
    };
    let settings = core.speech_settings();
    // Everything spoken is captioned, also what then fails to be spoken.
    let _ = tx.send(SpeechEvent::Caption(next.clone()));
    core.push_caption(&next);
    let started = match local.start(&next, &settings.params) {
        Ok(u) => Ok((u, local.name().to_string())),
        Err(e) => match (settings.cloud_fallback, cloud) {
            (true, Some(c)) => match cloud_allowed(core, &next, c.name()) {
                Ok(()) => c
                    .start(&next, &settings.params)
                    .map(|u| (u, c.name().to_string())),
                Err(e) => Err(e),
            },
            _ => Err(e),
        },
    };
    match started {
        Ok((u, engine)) => {
            core.store()
                .write(|tx2| {
                    jarvis_store::events::publish_in(
                        tx2,
                        "voice",
                        "speech.started",
                        json!({"engine": engine, "chars": next.chars().count()})
                            .to_string()
                            .as_bytes(),
                    )?;
                    Ok(())
                })
                .ok();
            // A stop that came while the engine was starting wins.
            let mut s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if s.epoch != epoch {
                drop(s);
                let mut u = u;
                u.stop();
                return;
            }
            s.current = Some(u);
            core.set_speaking(true);
            let _ = tx.send(SpeechEvent::Started(engine));
        }
        Err(e) => {
            let _ = tx.send(SpeechEvent::Failed(e.message));
        }
    }
}

/// A sentence leaves the machine only if it is plain public or internal text: restricted text is
/// refused by the egress policy, and text that would need redacting is not spoken by a cloud voice at
/// all (a redacted sentence would say something else). Allowed transfers are recorded without the text.
fn cloud_allowed(core: &Core, text: &str, engine: &str) -> Result<(), JarvisError> {
    let egress = Egress::new((*core.classifier).clone());
    let p = egress.prepare(&Destination::Cloud(engine.to_string()), "", &[], text)?;
    if p.record.redactions > 0 || p.record.class >= Class::Confidential {
        return Err(JarvisError::new(
            ErrorCode::PermissionDenied,
            "sensitive text is not sent to a cloud voice",
        ));
    }
    record_transfer(core.store(), &p.record)
}

impl crate::converse::Say for Speech {
    fn say(&self, text: &str) -> Result<(), JarvisError> {
        self.speak(text)
    }
}

impl Core {
    /// Record that speech ended (no text: the log is not encrypted).
    pub(crate) fn speech_note(&self, kind: &str) {
        let _ = self.store().write(|tx| {
            jarvis_store::events::publish_in(tx, "voice", kind, b"{}")?;
            Ok(())
        });
    }
}

#[cfg(test)]
mod speakable_tests {
    use super::speakable;

    #[test]
    fn marks_links_and_code_are_not_read_out() {
        let t = "# Title\n- a **bold** point\nSee https://example.org/x now\n```\nlet x = 1;\n```\nDone";
        assert_eq!(
            speakable(t),
            "Title. a bold point. See link now. Code omitted. Done"
        );
    }

    #[test]
    fn plain_sentences_stay_as_they_are_and_empty_input_stays_empty() {
        assert_eq!(speakable("Ciao, come stai?"), "Ciao, come stai?");
        assert_eq!(speakable("  "), "");
    }
}

#[cfg(test)]
mod voices_tests {
    use super::parse_voices;

    #[test]
    fn the_voice_listing_is_read_into_names_and_languages() {
        let t = "Alice               it_IT    # Ciao, mi chiamo Alice.\nEddy (English (US)) en_US    # Hello!\nnot a voice line\n";
        assert_eq!(
            parse_voices(t),
            vec![
                ("Alice".to_string(), "it_IT".to_string()),
                ("Eddy (English (US))".to_string(), "en_US".to_string())
            ]
        );
    }
}

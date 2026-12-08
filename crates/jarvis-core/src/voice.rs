//! Voice input (REQ-VOICE-001): voice activity detection, a wake-word detector that is off unless the
//! owner turned it on (and then nothing opens a microphone while it is off), push-to-talk, a streaming
//! recognizer and interruption of playback. The detector and the recognizer are traits: the ones here
//! work on synthetic tones so everything can be tested without a real engine or a real microphone;
//! real engines (decisions D10 and D11) plug in behind the same traits.
//!
//! Transcripts are returned to the caller only. The event log records that something was heard and how
//! long it was, never what was said, because the log is not encrypted and a transcript is private.

use crate::audio::{AudioFrame, AudioSession};
use crate::capture::CaptureSource;
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// An utterance ends by itself after this long, whatever the recognizer says.
const MAX_UTTERANCE: Duration = Duration::from_secs(30);
/// After the wake word, silence for this long cancels the wait.
pub const NO_SPEECH: Duration = Duration::from_secs(5);

/// Silence that ends a sentence. A thinking pause inside a sentence is shorter than this, so the sentence
/// is not cut in two (it was 200 ms, which cut sentences at every breath).
const END_OF_SPEECH_MS: u64 = 700;

// ---- voice activity detection ----

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum VadEvent {
    /// Speech began at this capture time (milliseconds).
    Start(u64),
    /// Speech ended at this capture time: the end of the last voiced frame, not of the silence.
    End(u64),
}

/// Energy-based detector with a minimum speech length (so a click is not speech) and a hangover (so a
/// short pause is not the end). Deterministic: the same frames give the same events.
pub struct Vad {
    threshold: f64,
    hangover_ms: u64,
    min_speech_ms: u64,
    speaking: bool,
    run_ms: u64,
    run_start: u64,
    silence_ms: u64,
    last_voiced_end: u64,
}

impl Vad {
    pub fn new(threshold_rms: f64, hangover_ms: u64, min_speech_ms: u64) -> Self {
        Vad {
            threshold: threshold_rms,
            hangover_ms,
            min_speech_ms,
            speaking: false,
            run_ms: 0,
            run_start: 0,
            silence_ms: 0,
            last_voiced_end: 0,
        }
    }

    pub fn standard() -> Self {
        Self::new(1_000.0, 200, 30)
    }

    /// The detector that ends a spoken sentence: it waits out a breath or a thinking pause.
    pub fn conversational() -> Self {
        Self::new(1_000.0, END_OF_SPEECH_MS, 30)
    }

    pub fn reset(&mut self) {
        *self = Vad::new(self.threshold, self.hangover_ms, self.min_speech_ms);
    }

    pub fn speaking(&self) -> bool {
        self.speaking
    }

    pub fn feed(&mut self, f: &AudioFrame) -> Option<VadEvent> {
        let rms = (f
            .samples
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum::<f64>()
            / f.samples.len().max(1) as f64)
            .sqrt();
        let voiced = rms >= self.threshold;
        let dur = f.duration_ms();
        if !self.speaking {
            if voiced {
                if self.run_ms == 0 {
                    self.run_start = f.t_ms;
                }
                self.run_ms += dur;
                if self.run_ms >= self.min_speech_ms {
                    self.speaking = true;
                    self.silence_ms = 0;
                    self.last_voiced_end = f.t_ms + dur;
                    return Some(VadEvent::Start(self.run_start));
                }
            } else {
                self.run_ms = 0;
            }
            return None;
        }
        if voiced {
            self.silence_ms = 0;
            self.last_voiced_end = f.t_ms + dur;
            return None;
        }
        self.silence_ms += dur;
        if self.silence_ms >= self.hangover_ms {
            self.speaking = false;
            self.run_ms = 0;
            return Some(VadEvent::End(self.last_voiced_end));
        }
        None
    }
}

// ---- engines behind traits ----

/// Looks at a stream of frames for the wake word.
pub trait WakeDetector {
    fn feed(&mut self, f: &AudioFrame) -> bool;
    fn reset(&mut self);
}

/// Turns frames into text as they arrive.
pub trait Recognizer {
    /// Called for every frame of an utterance; returns the text so far when it changed.
    fn accept(&mut self, f: &AudioFrame) -> Result<Option<String>, JarvisError>;
    fn finish(&mut self) -> Result<String, JarvisError>;
}

/// Where the assistant's own speech goes; stopped when the owner speaks or presses the key.
pub trait Playback: Send + Sync {
    fn is_playing(&self) -> bool;
    fn stop(&self);
}

/// Amplitude of one frequency in a frame (Goertzel), in the units of the samples.
pub fn tone_amplitude(f: &AudioFrame, freq: f64) -> f64 {
    let n = f.samples.len() as f64;
    let w = 2.0 * std::f64::consts::PI * freq / f64::from(f.rate);
    let c = 2.0 * w.cos();
    let (mut s1, mut s2) = (0.0f64, 0.0f64);
    for &x in &f.samples {
        let s = f64::from(x) + c * s1 - s2;
        s2 = s1;
        s1 = s;
    }
    let power = s1 * s1 + s2 * s2 - c * s1 * s2;
    2.0 * power.max(0.0).sqrt() / n
}

/// Wake word for tests and development: 150 ms of a 1 kHz tone. `sensitivity` 1 to 10 lowers the
/// amplitude it needs (1 needs a loud tone, 10 a faint one).
pub struct ToneWake {
    threshold: f64,
    run_ms: u64,
}

impl ToneWake {
    pub fn new(sensitivity: u8) -> Self {
        let s = f64::from(sensitivity.clamp(1, 10));
        ToneWake {
            threshold: 6_000.0 - (s - 1.0) * 600.0,
            run_ms: 0,
        }
    }
}

impl WakeDetector for ToneWake {
    fn feed(&mut self, f: &AudioFrame) -> bool {
        if tone_amplitude(f, 1_000.0) >= self.threshold {
            self.run_ms += f.duration_ms();
        } else {
            self.run_ms = 0;
        }
        self.run_ms >= 150
    }

    fn reset(&mut self) {
        self.run_ms = 0;
    }
}

/// Recognizer for tests: a tone is a word (400 Hz hello, 600 Hz jarvis, 800 Hz open, 1200 Hz notes),
/// recognized once the tone has held for five frames.
#[derive(Default)]
pub struct ToneWords {
    words: Vec<&'static str>,
    current: Option<&'static str>,
    held: u32,
    said: bool,
}

const TABLE: [(f64, &str); 4] = [
    (400.0, "hello"),
    (600.0, "jarvis"),
    (800.0, "open"),
    (1_200.0, "notes"),
];

impl Recognizer for ToneWords {
    fn accept(&mut self, f: &AudioFrame) -> Result<Option<String>, JarvisError> {
        let best = TABLE
            .iter()
            .map(|(hz, w)| (tone_amplitude(f, *hz), *w))
            .filter(|(a, _)| *a > 1_000.0)
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, w)| w);
        if best == self.current {
            self.held += 1;
        } else {
            self.current = best;
            self.held = 1;
            self.said = false;
        }
        match self.current {
            Some(w) if self.held >= 5 && !self.said => {
                self.said = true;
                self.words.push(w);
                Ok(Some(self.words.join(" ")))
            }
            _ => Ok(None),
        }
    }

    fn finish(&mut self) -> Result<String, JarvisError> {
        Ok(self.words.join(" "))
    }
}

// ---- settings ----

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct VoiceSettings {
    pub wake_enabled: bool,
    pub sensitivity: u8,
}

impl Core {
    pub fn voice_settings(&self) -> VoiceSettings {
        self.store()
            .read(|c| {
                c.query_row(
                    "SELECT wake_enabled, sensitivity FROM voice_settings WHERE id=1",
                    [],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
                )
            })
            .map_or(
                VoiceSettings {
                    wake_enabled: false,
                    sensitivity: 5,
                },
                |(w, s)| VoiceSettings {
                    wake_enabled: w == 1,
                    sensitivity: s as u8,
                },
            )
    }

    /// Owner action.
    pub fn set_voice_settings(
        &self,
        wake: Option<bool>,
        sensitivity: Option<u8>,
    ) -> Result<(), JarvisError> {
        if sensitivity.is_some_and(|s| !(1..=10).contains(&s)) {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "sensitivity is 1 to 10",
            ));
        }
        self.store().write(|tx| {
            if let Some(w) = wake {
                tx.execute(
                    "UPDATE voice_settings SET wake_enabled=?1 WHERE id=1",
                    [i64::from(w)],
                )?;
            }
            if let Some(s) = sensitivity {
                tx.execute(
                    "UPDATE voice_settings SET sensitivity=?1 WHERE id=1",
                    [i64::from(s)],
                )?;
            }
            jarvis_store::events::publish_in(
                tx,
                "voice",
                "voice.settings",
                json!({"wake": wake, "sensitivity": sensitivity})
                    .to_string()
                    .as_bytes(),
            )?;
            Ok(())
        })
    }

    fn voice_note(&self, kind: &str, detail: serde_json::Value) {
        let _ = self.store().write(|tx| {
            jarvis_store::events::publish_in(tx, "voice", kind, detail.to_string().as_bytes())?;
            Ok(())
        });
    }
}

// ---- the key ----

/// What the push-to-talk key drives. A voice engine installs one with [`Core::set_voice_key`]; until
/// then the key does nothing, and says so.
pub trait VoiceKey: Send + Sync {
    fn press(&self) -> Result<(), JarvisError>;
    fn release(&self);
}

impl Core {
    pub fn set_voice_key(&self, k: Arc<dyn VoiceKey>) {
        *self
            .voice_key
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(k);
    }

    /// Remove the engine (also done on shutdown, so the engine and the core do not keep each other alive).
    pub fn clear_voice_key(&self) {
        *self
            .voice_key
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    fn voice_key(&self) -> Result<Arc<dyn VoiceKey>, JarvisError> {
        self.voice_key
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| {
                JarvisError::new(
                    ErrorCode::CapabilityUnavailable,
                    "no voice engine is installed",
                )
            })
    }

    /// The key went down. Refused without the microphone permission whatever engine is installed.
    pub fn voice_press(&self) -> Result<(), JarvisError> {
        let k = match self.voice_key() {
            Ok(k) => k,
            Err(e) => {
                self.voice_note("voice.error", json!({}));
                return Err(e);
            }
        };
        match self.permission_state("microphone", "*") {
            Ok(state) if state == "GRANTED" => {}
            Ok(_) => {
                self.voice_note("voice.error", json!({}));
                return Err(JarvisError::new(
                    ErrorCode::PermissionDenied,
                    "the owner has not allowed the microphone",
                ));
            }
            Err(e) => {
                self.voice_note("voice.error", json!({}));
                return Err(e);
            }
        }
        k.press()
    }

    /// The key went up (a release with nothing pressed is harmless).
    pub fn voice_release(&self) -> Result<(), JarvisError> {
        self.voice_key()?.release();
        Ok(())
    }
}

impl VoiceKey for VoiceInput {
    fn press(&self) -> Result<(), JarvisError> {
        VoiceInput::press(self)
    }
    fn release(&self) {
        VoiceInput::release(self);
    }
}

// ---- the controller ----

#[derive(Debug, PartialEq, Eq, Clone)]
pub enum VoiceEvent {
    /// The microphone is open and listening (for the wake word or for the key's utterance).
    Listening,
    Wake,
    Partial(String),
    Final(String),
    /// The utterance was cancelled; nothing more follows for it.
    Cancelled(String),
    Error(String),
    /// Listening ended (turned off, cancelled or the microphone went away).
    Stopped(String),
}

pub struct Deps {
    pub source: Box<dyn Fn() -> Box<dyn CaptureSource + Send> + Send + Sync>,
    pub detector: Box<dyn Fn(u8) -> Box<dyn WakeDetector + Send> + Send + Sync>,
    pub recognizer: Box<dyn Fn() -> Result<Box<dyn Recognizer + Send>, JarvisError> + Send + Sync>,
    pub sink: Arc<dyn Playback>,
    /// How long to wait for speech after the wake word ([`NO_SPEECH`] normally).
    pub no_speech: Duration,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Wake,
    PushToTalk,
}

struct Ctl {
    cancel: AtomicBool,
    release: AtomicBool,
}

pub struct VoiceInput {
    core: Arc<Core>,
    deps: Arc<Deps>,
    tx: Sender<VoiceEvent>,
    rx: Mutex<Receiver<VoiceEvent>>,
    run: Mutex<Option<(Arc<Ctl>, std::thread::JoinHandle<()>)>>,
}

impl VoiceInput {
    pub fn new(core: Arc<Core>, deps: Deps) -> Self {
        let (tx, rx) = channel();
        VoiceInput {
            core,
            deps: Arc::new(deps),
            tx,
            rx: Mutex::new(rx),
            run: Mutex::new(None),
        }
    }

    /// The next event, waiting up to `wait`.
    pub fn next_event(&self, wait: Duration) -> Option<VoiceEvent> {
        self.rx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .recv_timeout(wait)
            .ok()
    }

    pub fn active(&self) -> bool {
        self.run
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .is_some_and(|(_, h)| !h.is_finished())
    }

    /// Start listening for the wake word, only if the owner turned it on. Returns whether anything
    /// is listening: with the wake word off this opens nothing at all.
    pub fn start_background(&self) -> Result<bool, JarvisError> {
        if !self.core.voice_settings().wake_enabled {
            return Ok(false);
        }
        if self.active() {
            return Ok(true);
        }
        self.spawn(Mode::Wake)?;
        Ok(true)
    }

    /// The shortcut went down: stop whatever is being said, and listen until [`release`](Self::release).
    pub fn press(&self) -> Result<(), JarvisError> {
        self.stop();
        self.deps.sink.stop();
        let result = self.spawn(Mode::PushToTalk);
        if result.is_err() {
            self.core.voice_note("voice.error", json!({}));
        }
        result
    }

    /// The shortcut went up: the utterance ends and the final text arrives.
    pub fn release(&self) {
        if let Some((ctl, _)) = self
            .run
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
        {
            ctl.release.store(true, Ordering::SeqCst);
        }
    }

    /// Cancel: whatever is being heard is dropped, the microphone is released and nothing more is
    /// reported for it. Waits until that has happened.
    pub fn stop(&self) {
        let taken = self
            .run
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some((ctl, h)) = taken {
            ctl.cancel.store(true, Ordering::SeqCst);
            let _ = h.join();
        }
    }

    fn spawn(&self, mode: Mode) -> Result<(), JarvisError> {
        if self.core.permission_state("microphone", "*")? != "GRANTED" {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "the owner has not allowed the microphone",
            ));
        }
        let recognizer = (mode == Mode::PushToTalk)
            .then(|| (self.deps.recognizer)())
            .transpose()?;
        let ctl = Arc::new(Ctl {
            cancel: AtomicBool::new(false),
            release: AtomicBool::new(false),
        });
        let (core, deps, tx, c2) = (
            self.core.clone(),
            self.deps.clone(),
            self.tx.clone(),
            ctl.clone(),
        );
        let h = std::thread::spawn(move || run(&core, &deps, &tx, &c2, mode, recognizer));
        *self
            .run
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((ctl, h));
        Ok(())
    }
}

impl Drop for VoiceInput {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run(
    core: &Arc<Core>,
    deps: &Deps,
    tx: &Sender<VoiceEvent>,
    ctl: &Ctl,
    mode: Mode,
    mut recognizer: Option<Box<dyn Recognizer + Send>>,
) {
    let session = match AudioSession::start(core, (deps.source)(), 64, crate::audio::MAX_SESSION_MS)
    {
        Ok(s) => s,
        Err(e) => {
            report_error(core, tx, e);
            return;
        }
    };
    core.voice_note(
        "voice.listening",
        json!({"mode": if mode == Mode::Wake { "wake" } else { "push_to_talk" }}),
    );
    let _ = tx.send(VoiceEvent::Listening);
    let sensitivity = core.voice_settings().sensitivity;
    let mut detector = (mode == Mode::Wake).then(|| (deps.detector)(sensitivity));
    let mut vad = Vad::conversational();
    let mut saw_speech = false;
    let mut utterance_start = Instant::now();
    let mut last_check = Instant::now();
    let mut ended = "listening ended".to_string();
    'outer: loop {
        if ctl.cancel.load(Ordering::SeqCst) {
            if recognizer.take().is_some() {
                let _ = tx.send(VoiceEvent::Cancelled("cancelled".into()));
                core.voice_note("voice.cancelled", json!({}));
            }
            ended = "cancelled".into();
            break;
        }
        if mode == Mode::Wake && last_check.elapsed() >= Duration::from_millis(250) {
            last_check = Instant::now();
            if !core.voice_settings().wake_enabled {
                ended = "wake word turned off".into();
                break;
            }
        }
        if recognizer.is_some() && utterance_start.elapsed() >= MAX_UTTERANCE {
            finish(core, tx, recognizer.take());
            if mode == Mode::PushToTalk {
                break;
            }
        }
        if mode == Mode::PushToTalk && ctl.release.load(Ordering::SeqCst) {
            // Frames already captured belong to the utterance.
            for f in session.read(64) {
                if let Some(r) = recognizer.as_mut() {
                    match r.accept(&f) {
                        Ok(Some(t)) => {
                            let _ = tx.send(VoiceEvent::Partial(t));
                        }
                        Ok(None) => {}
                        Err(e) => {
                            report_error(core, tx, e);
                            recognizer = None;
                            break;
                        }
                    }
                }
            }
            finish(core, tx, recognizer.take());
            break;
        }
        if recognizer.is_some()
            && mode == Mode::Wake
            && !saw_speech
            && utterance_start.elapsed() >= deps.no_speech
        {
            recognizer = None;
            let _ = tx.send(VoiceEvent::Cancelled(
                "no speech after the wake word".into(),
            ));
            core.voice_note("voice.cancelled", json!({}));
            if let Some(d) = detector.as_mut() {
                d.reset();
            }
            vad.reset();
        }
        let frames = session.read(32);
        if frames.is_empty() {
            if session.finished() {
                ended = "the microphone went away".into();
                break;
            }
            std::thread::sleep(Duration::from_millis(3));
            continue;
        }
        for f in frames {
            let ev = vad.feed(&f);
            if matches!(ev, Some(VadEvent::Start(_))) && deps.sink.is_playing() {
                // The owner is talking over the assistant.
                deps.sink.stop();
            }
            if let (None, Some(d)) = (&recognizer, detector.as_mut()) {
                if d.feed(&f) {
                    // Silence first, then tell anyone: the assistant stops talking the moment it is addressed.
                    deps.sink.stop();
                    let _ = tx.send(VoiceEvent::Wake);
                    core.voice_note("voice.wake", json!({}));
                    d.reset();
                    // The speech detector keeps running: the wake word's own speech is already
                    // "speaking", so its end is not mistaken for the command (saw_speech is false).
                    recognizer = match (deps.recognizer)() {
                        Ok(r) => Some(r),
                        Err(e) => {
                            report_error(core, tx, e);
                            ended = "speech recognition unavailable".into();
                            break 'outer;
                        }
                    };
                    saw_speech = false;
                    utterance_start = Instant::now();
                    continue;
                }
            }
            if let Some(r) = recognizer.as_mut() {
                match r.accept(&f) {
                    Ok(Some(t)) => {
                        let _ = tx.send(VoiceEvent::Partial(t));
                    }
                    Ok(None) => {}
                    Err(e) => {
                        report_error(core, tx, e);
                        ended = "speech recognition failed".into();
                        break 'outer;
                    }
                }
                match ev {
                    Some(VadEvent::Start(_)) => saw_speech = true,
                    Some(VadEvent::End(_)) if mode == Mode::Wake && saw_speech => {
                        finish(core, tx, recognizer.take());
                        vad.reset();
                        if ctl.cancel.load(Ordering::SeqCst) {
                            continue 'outer;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if let Err(e) = session.cancel() {
        report_error(core, tx, e);
    }
    let _ = tx.send(VoiceEvent::Stopped(ended));
}

fn finish(core: &Core, tx: &Sender<VoiceEvent>, r: Option<Box<dyn Recognizer + Send>>) {
    if let Some(mut r) = r {
        match r.finish() {
            Ok(text) => {
                let clean: String = text
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(crate::converse::MAX_TURN)
                    .collect();
                let clean = crate::polish::polish(clean.trim()).0;
                core.voice_note("voice.final", json!({"chars": clean.chars().count()}));
                if !clean.is_empty() {
                    let _ = tx.send(VoiceEvent::Final(clean));
                }
            }
            Err(e) => {
                report_error(core, tx, e);
            }
        }
    }
}

fn report_error(core: &Core, tx: &Sender<VoiceEvent>, error: JarvisError) {
    core.voice_note("voice.error", json!({}));
    let _ = tx.send(VoiceEvent::Error(error.message));
}

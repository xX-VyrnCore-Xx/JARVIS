//! Voice input (REQ-VOICE-001): activity detection, a wake word that is off unless turned on,
//! push-to-talk, streaming results and interruption of playback. Real core and database; the
//! microphone, the wake word and the recognizer are synthetic, so nothing here hears anything.

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_core::audio::AudioFrame;
use jarvis_core::capture::{CaptureSource, Poll};
use jarvis_core::policy::Gate;
use jarvis_core::voice::{
    tone_amplitude, Deps, Playback, ToneWake, ToneWords, Vad, VadEvent, VoiceEvent, VoiceInput,
};
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jvoi-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

#[derive(Clone, Copy, Debug)]
enum Sig {
    Silence,
    Tone(f64, f64),
}

/// Frames of 10 ms at 16 kHz for a script of (milliseconds, signal) segments.
fn frames(script: &[(u64, Sig)]) -> Vec<AudioFrame> {
    let mut out = vec![];
    let (mut seq, mut t, mut phase, mut rng) = (0u64, 0u64, 0f64, 0x9E37_79B9_7F4A_7C15u64);
    for &(ms, sig) in script {
        for _ in 0..ms / 10 {
            let samples = (0..160)
                .map(|_| {
                    rng ^= rng << 13;
                    rng ^= rng >> 7;
                    rng ^= rng << 17;
                    let noise = (rng % 61) as f64 - 30.0;
                    match sig {
                        Sig::Silence => noise as i16,
                        Sig::Tone(hz, amp) => {
                            phase += 2.0 * std::f64::consts::PI * hz / 16_000.0;
                            (amp * phase.sin() + noise) as i16
                        }
                    }
                })
                .collect();
            out.push(AudioFrame {
                seq,
                t_ms: t,
                rate: 16_000,
                samples,
            });
            seq += 1;
            t += 10;
        }
    }
    out
}

#[derive(Default)]
struct Probe {
    opens: AtomicUsize,
    closes: AtomicUsize,
    made: AtomicUsize,
    fail_open: std::sync::atomic::AtomicBool,
    /// Frames handed to the session so far.
    delivered: AtomicUsize,
    /// When each tone segment's first frame was handed out.
    onsets: Mutex<Vec<Instant>>,
}

enum After {
    Quiet,
}

/// A microphone that plays a script in real time.
struct Mic {
    p: Arc<Probe>,
    frames: std::collections::VecDeque<AudioFrame>,
    after: After,
    last_tone: bool,
    born: Instant,
}

impl CaptureSource for Mic {
    fn open(&mut self) -> Result<(), JarvisError> {
        self.p.opens.fetch_add(1, Ordering::SeqCst);
        if self.p.fail_open.load(Ordering::SeqCst) {
            Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "test microphone unavailable",
            ))
        } else {
            Ok(())
        }
    }
    fn poll(&mut self, wait: Duration) -> Poll {
        if let Some(f) = self.frames.pop_front() {
            std::thread::sleep(Duration::from_millis(10));
            self.p.delivered.fetch_add(1, Ordering::SeqCst);
            let tone = f.samples.iter().any(|s| s.abs() > 1000);
            if tone && !self.last_tone {
                self.p.onsets.lock().unwrap().push(Instant::now());
            }
            self.last_tone = tone;
            return Poll::Frame(f.encode());
        }
        match self.after {
            After::Quiet if self.born.elapsed() > Duration::from_secs(20) => Poll::End,
            After::Quiet => {
                std::thread::sleep(wait);
                Poll::Idle
            }
        }
    }
    fn close(&mut self) {
        self.p.closes.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct Speaker {
    playing: std::sync::atomic::AtomicBool,
    stops: Mutex<Vec<Instant>>,
}

impl Playback for Speaker {
    fn is_playing(&self) -> bool {
        self.playing.load(Ordering::SeqCst)
    }
    fn stop(&self) {
        self.playing.store(false, Ordering::SeqCst);
        self.stops.lock().unwrap().push(Instant::now());
    }
}

fn deps(p: &Arc<Probe>, script: Vec<AudioFrame>, after: After, spk: &Arc<Speaker>) -> Deps {
    deps_ns(p, script, after, spk, Duration::from_secs(5))
}

fn deps_ns(
    p: &Arc<Probe>,
    script: Vec<AudioFrame>,
    after: After,
    spk: &Arc<Speaker>,
    no_speech: Duration,
) -> Deps {
    let (p2, script) = (p.clone(), Arc::new(script));
    let after = Arc::new(Mutex::new(Some(after)));
    Deps {
        source: Box::new(move || {
            p2.made.fetch_add(1, Ordering::SeqCst);
            Box::new(Mic {
                p: p2.clone(),
                frames: script.iter().cloned().collect(),
                after: after.lock().unwrap().take().unwrap_or(After::Quiet),
                last_tone: false,
                born: Instant::now(),
            })
        }),
        detector: Box::new(|s| Box::new(ToneWake::new(s))),
        recognizer: Box::new(|| Ok(Box::new(ToneWords::default()))),
        sink: spk.clone(),
        no_speech,
    }
}

fn grant(core: &Core) {
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
}

/// Collect events until `done` says stop or `secs` pass.
fn collect(
    v: &VoiceInput,
    secs: u64,
    mut done: impl FnMut(&VoiceEvent) -> bool,
) -> Vec<VoiceEvent> {
    // Audio is paced in real time, so a loaded shared runner needs a longer wait for the same events;
    // this bounds how long we wait, it does not change what must arrive.
    let secs = if std::env::var_os("CI").is_some() {
        secs * 6
    } else {
        secs
    };
    let t = Instant::now();
    let mut out = vec![];
    while t.elapsed() < Duration::from_secs(secs) {
        if let Some(e) = v.next_event(Duration::from_millis(50)) {
            let stop = done(&e);
            out.push(e);
            if stop {
                break;
            }
        }
    }
    out
}

fn hello_jarvis() -> Vec<(u64, Sig)> {
    vec![
        (300, Sig::Tone(400.0, 8000.0)),
        (300, Sig::Tone(600.0, 8000.0)),
    ]
}

#[test]
fn the_tone_helper_and_the_detector_find_what_they_should() {
    let f = &frames(&[(10, Sig::Tone(400.0, 5000.0))])[0];
    let a = tone_amplitude(f, 400.0);
    assert!((4000.0..=6000.0).contains(&a), "{a}");
    assert!(tone_amplitude(f, 1000.0) < 600.0);
    // The detector is deterministic.
    let corpus = frames(&[
        (300, Sig::Silence),
        (600, Sig::Tone(400.0, 8000.0)),
        (500, Sig::Silence),
    ]);
    let run = |v: &mut Vad| corpus.iter().filter_map(|f| v.feed(f)).collect::<Vec<_>>();
    assert_eq!(run(&mut Vad::standard()), run(&mut Vad::standard()));
}

#[test]
fn test_voice_001_activity_detection_cuts_speech_from_silence_within_a_frame_or_three() {
    let near = |got: u64, want: u64| got.abs_diff(want) <= 30;
    let corpus = frames(&[
        (300, Sig::Silence),
        (600, Sig::Tone(400.0, 8000.0)),
        (500, Sig::Silence),
    ]);
    let mut v = Vad::standard();
    let ev: Vec<VadEvent> = corpus.iter().filter_map(|f| v.feed(f)).collect();
    assert_eq!(ev.len(), 2, "{ev:?}");
    assert!(
        matches!(ev[0], VadEvent::Start(t) if near(t, 300)),
        "{ev:?}"
    );
    assert!(matches!(ev[1], VadEvent::End(t) if near(t, 900)), "{ev:?}");
    // Noise alone is not speech; a 20 ms click is not speech.
    let mut v = Vad::standard();
    assert!(frames(&[(2000, Sig::Silence)])
        .iter()
        .all(|f| v.feed(f).is_none()));
    let mut v = Vad::standard();
    let click = frames(&[
        (200, Sig::Silence),
        (20, Sig::Tone(400.0, 9000.0)),
        (400, Sig::Silence),
    ]);
    assert!(
        click.iter().all(|f| v.feed(f).is_none()),
        "a click is not speech"
    );
    // A short pause inside speech does not end it; a long one does.
    let mut v = Vad::standard();
    let short = frames(&[
        (100, Sig::Tone(400.0, 8000.0)),
        (100, Sig::Silence),
        (100, Sig::Tone(400.0, 8000.0)),
        (400, Sig::Silence),
    ]);
    let ev: Vec<_> = short.iter().filter_map(|f| v.feed(f)).collect();
    assert_eq!(ev.len(), 2, "one utterance: {ev:?}");
    let mut v = Vad::standard();
    let long = frames(&[
        (100, Sig::Tone(400.0, 8000.0)),
        (300, Sig::Silence),
        (100, Sig::Tone(400.0, 8000.0)),
        (400, Sig::Silence),
    ]);
    assert_eq!(
        long.iter().filter_map(|f| v.feed(f)).count(),
        4,
        "two utterances"
    );
}

#[test]
fn test_voice_001_with_the_wake_word_off_nothing_listens_and_no_microphone_is_opened() {
    let core = start(&tmp("off").join("d"));
    grant(&core);
    assert!(!core.voice_settings().wake_enabled, "off by default");
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    let v = VoiceInput::new(
        core.clone(),
        deps(&p, frames(&hello_jarvis()), After::Quiet, &spk),
    );
    assert!(!v.start_background().unwrap());
    std::thread::sleep(Duration::from_millis(400));
    assert!(!v.active());
    let rows: i64 = core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM capture_sessions", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(
        (
            p.made.load(Ordering::SeqCst),
            p.opens.load(Ordering::SeqCst),
            rows
        ),
        (0, 0, 0),
        "no source was even created"
    );
    assert!(v.next_event(Duration::from_millis(50)).is_none());
    // Enabled but not allowed to use the microphone: still nothing is opened.
    core.set_voice_settings(Some(true), None).unwrap();
    core.set_permission("microphone", "*", "revoke", None)
        .unwrap();
    assert_eq!(
        v.start_background().unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(v.press().unwrap_err().code, ErrorCode::PermissionDenied);
    assert_eq!(p.opens.load(Ordering::SeqCst), 0);
    core.shutdown();
}

#[test]
fn test_voice_001_the_wake_word_starts_an_utterance_that_streams_in_order_and_ends_by_itself() {
    let dir = tmp("wake");
    let data = dir.join("d");
    let core = start(&data);
    grant(&core);
    core.set_voice_settings(Some(true), Some(5)).unwrap();
    let mut script = vec![
        (500, Sig::Silence),
        (200, Sig::Tone(1000.0, 4500.0)),
        (800, Sig::Silence),
    ];
    script.extend(hello_jarvis());
    // A sentence ends after 700 ms of silence (a breath is not the end), so the quiet after it is longer.
    script.push((1000, Sig::Silence));
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    // The wait for speech after the wake word is wall-clock time: a loaded runner paces the frames slowly,
    // so this test allows far longer than the product default (the give-up itself is tested elsewhere).
    let v = VoiceInput::new(
        core.clone(),
        deps_ns(
            &p,
            frames(&script),
            After::Quiet,
            &spk,
            Duration::from_secs(60),
        ),
    );
    assert!(v.start_background().unwrap());
    let ev = collect(&v, 10, |e| matches!(e, VoiceEvent::Final(_)));
    assert_eq!(
        ev,
        vec![
            VoiceEvent::Listening,
            VoiceEvent::Wake,
            VoiceEvent::Partial("hello".into()),
            VoiceEvent::Partial("hello jarvis".into()),
            VoiceEvent::Final("Hello jarvis".into()),
        ]
    );
    assert!(v.active(), "it keeps listening for the next wake word");
    v.stop();
    assert_eq!(
        v.next_event(Duration::from_secs(1)),
        Some(VoiceEvent::Stopped("cancelled".into()))
    );
    assert_eq!(
        (
            p.opens.load(Ordering::SeqCst),
            p.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    // The log says something was heard, never what.
    let kinds: Vec<(String, String)> = core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .into_iter()
        .map(|e| (e.kind, String::from_utf8_lossy(&e.payload).into_owned()))
        .collect();
    assert!(
        kinds.iter().any(|(k, _)| k == "voice.wake")
            && kinds.iter().any(|(k, _)| k == "voice.final")
    );
    assert!(
        kinds.iter().all(|(_, pl)| !pl.contains("jarvis")),
        "{kinds:?}"
    );
    core.shutdown();
    let mut all = std::fs::read(data.join("jarvis.db")).unwrap();
    if let Ok(w) = std::fs::read(data.join("jarvis.db-wal")) {
        all.extend(w);
    }
    assert!(
        !all.windows(12).any(|w| w == b"hello jarvis"),
        "the transcript is not stored"
    );
}

#[test]
fn sensitivity_decides_whether_a_faint_wake_word_is_heard() {
    let faint = [
        (300, Sig::Silence),
        (400, Sig::Tone(1000.0, 2000.0)),
        (800, Sig::Silence),
    ];
    let heard = |sens: u8| {
        let core = start(&tmp(&format!("sens{sens}")).join("d"));
        grant(&core);
        core.set_voice_settings(Some(true), Some(sens)).unwrap();
        let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
        let v = VoiceInput::new(core.clone(), deps(&p, frames(&faint), After::Quiet, &spk));
        v.start_background().unwrap();
        let ev = collect(&v, 2, |e| matches!(e, VoiceEvent::Wake));
        v.stop();
        core.shutdown();
        ev.contains(&VoiceEvent::Wake)
    };
    assert!(
        !heard(1),
        "a faint word is missed at the lowest sensitivity"
    );
    assert!(heard(9), "and heard at a high one");
    let core = start(&tmp("sens-bad").join("d"));
    assert!(
        core.set_voice_settings(None, Some(0)).is_err()
            && core.set_voice_settings(None, Some(11)).is_err()
    );
    core.shutdown();
}

#[test]
fn turning_the_wake_word_off_stops_the_listening_and_releases_the_microphone() {
    let core = start(&tmp("turnoff").join("d"));
    grant(&core);
    core.set_voice_settings(Some(true), None).unwrap();
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    let v = VoiceInput::new(
        core.clone(),
        deps(&p, frames(&[(200, Sig::Silence)]), After::Quiet, &spk),
    );
    v.start_background().unwrap();
    assert_eq!(
        v.next_event(Duration::from_secs(2)),
        Some(VoiceEvent::Listening)
    );
    let t = Instant::now();
    core.set_voice_settings(Some(false), None).unwrap();
    let ev = collect(&v, 3, |e| matches!(e, VoiceEvent::Stopped(_)));
    assert_eq!(ev, vec![VoiceEvent::Stopped("wake word turned off".into())]);
    assert!(t.elapsed() < Duration::from_secs(1), "{:?}", t.elapsed());
    assert_eq!(
        (
            p.opens.load(Ordering::SeqCst),
            p.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    assert!(core.capture_state().unwrap()["active"]
        .as_array()
        .unwrap()
        .is_empty());
    core.shutdown();
}

#[test]
fn test_voice_001_push_to_talk_works_without_the_wake_word_and_ends_on_release() {
    let core = start(&tmp("ptt").join("d"));
    grant(&core);
    assert!(!core.voice_settings().wake_enabled);
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    spk.playing.store(true, Ordering::SeqCst);
    let v = VoiceInput::new(
        core.clone(),
        deps(&p, frames(&hello_jarvis()), After::Quiet, &spk),
    );
    let t = Instant::now();
    v.press().unwrap();
    assert!(!spk.is_playing(), "pressing the key silences the assistant");
    assert!(
        t.elapsed()
            < Duration::from_millis(if std::env::var_os("CI").is_some() {
                500
            } else {
                100
            })
    );
    assert_eq!(
        v.next_event(Duration::from_secs(2)),
        Some(VoiceEvent::Listening)
    );
    // The frames are spoken (a slow machine stretches the 10 ms pacing, so wait for them, not for a time).
    assert!(wait(10, || p.delivered.load(Ordering::SeqCst) == 60));
    std::thread::sleep(Duration::from_millis(100));
    v.release();
    let ev = collect(&v, 3, |e| matches!(e, VoiceEvent::Stopped(_)));
    assert!(
        ev.contains(&VoiceEvent::Final("Hello jarvis".into())),
        "{ev:?}"
    );
    assert_eq!(
        (
            p.opens.load(Ordering::SeqCst),
            p.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    assert!(
        wait(10, || !v.active()),
        "the session ends after the release"
    );
    core.shutdown();
}

#[test]
fn an_asynchronous_microphone_failure_emits_a_sanitized_voice_error() {
    let core = start(&tmp("mic-failure").join("d"));
    grant(&core);
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    p.fail_open.store(true, Ordering::SeqCst);
    let v = VoiceInput::new(
        core.clone(),
        deps(&p, frames(&hello_jarvis()), After::Quiet, &spk),
    );

    v.press().unwrap();
    assert_eq!(
        v.next_event(Duration::from_secs(2)),
        Some(VoiceEvent::Listening)
    );
    assert!(wait(5, || core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .iter()
        .any(|event| event.kind == "voice.error")));
    assert!(core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .iter()
        .any(|event| event.kind == "voice.error" && event.payload == b"{}"));

    v.stop();
    core.shutdown();
}

#[test]
fn test_voice_001_speaking_over_the_assistant_stops_it_promptly_and_not_before() {
    let core = start(&tmp("barge").join("d"));
    grant(&core);
    core.set_voice_settings(Some(true), None).unwrap();
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    spk.playing.store(true, Ordering::SeqCst);
    let script = [
        (700, Sig::Silence),
        (400, Sig::Tone(400.0, 8000.0)),
        (300, Sig::Silence),
    ];
    let v = VoiceInput::new(core.clone(), deps(&p, frames(&script), After::Quiet, &spk));
    v.start_background().unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        spk.is_playing() && spk.stops.lock().unwrap().is_empty(),
        "silence does not interrupt"
    );
    assert!(wait(5, || !spk.is_playing()));
    let onset = p.onsets.lock().unwrap()[0];
    let stop = spk.stops.lock().unwrap()[0];
    let ms = stop.duration_since(onset).as_millis();
    assert!(
        ms < if std::env::var_os("CI").is_some() {
            500
        } else {
            150
        },
        "playback stopped {ms} ms after the owner began to speak"
    );
    v.stop();
    core.shutdown();
}

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

#[test]
fn a_cancelled_utterance_yields_nothing_more_and_a_quiet_wake_is_given_up() {
    let core = start(&tmp("cancel").join("d"));
    grant(&core);
    core.set_voice_settings(Some(true), None).unwrap();
    let mut script = vec![(200, Sig::Tone(1000.0, 4500.0)), (100, Sig::Silence)];
    script.push((1500, Sig::Tone(400.0, 8000.0)));
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    let v = VoiceInput::new(core.clone(), deps(&p, frames(&script), After::Quiet, &spk));
    v.start_background().unwrap();
    let ev = collect(&v, 5, |e| matches!(e, VoiceEvent::Partial(_)));
    assert!(ev.contains(&VoiceEvent::Wake) && matches!(ev.last(), Some(VoiceEvent::Partial(_))));
    v.stop();
    let rest = collect(&v, 1, |_| false);
    assert_eq!(
        rest,
        vec![
            VoiceEvent::Cancelled("cancelled".into()),
            VoiceEvent::Stopped("cancelled".into())
        ],
        "nothing but the cancellation follows"
    );
    assert_eq!(
        (
            p.opens.load(Ordering::SeqCst),
            p.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    // A wake word followed by silence is given up and the listening goes on.
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    let script = [(200, Sig::Tone(1000.0, 4500.0)), (1500, Sig::Silence)];
    let v = VoiceInput::new(
        core.clone(),
        deps_ns(
            &p,
            frames(&script),
            After::Quiet,
            &spk,
            Duration::from_millis(600),
        ),
    );
    v.start_background().unwrap();
    let ev = collect(&v, 5, |e| matches!(e, VoiceEvent::Cancelled(_)));
    assert!(
        ev.contains(&VoiceEvent::Cancelled(
            "no speech after the wake word".into()
        )),
        "{ev:?}"
    );
    assert!(v.active());
    drop(v);
    assert_eq!(
        p.opens.load(Ordering::SeqCst),
        p.closes.load(Ordering::SeqCst)
    );
    core.shutdown();
}

fn call(cl: &mut Client, method: &str, key: &str, payload: &Value) -> (String, String) {
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), "owner", method, key, 10_000);
    r.payload = payload.as_str().map_or_else(
        || payload.to_string().into_bytes(),
        |s| s.as_bytes().to_vec(),
    );
    let resp = cl.call(&r).unwrap();
    (
        resp.status,
        String::from_utf8_lossy(&resp.payload).into_owned(),
    )
}

#[test]
fn the_owner_sets_voice_options_over_ipc_and_the_shell_cannot() {
    let dir = tmp("ipc");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let (_, b) = call(&mut cl, "get.voice", "", &json!(""));
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap(),
        json!({"wake": false, "sensitivity": 5, "helper": false, "listening": false})
    );
    let (st, b) = call(
        &mut cl,
        "set.voice",
        "v1",
        &json!({"wake": true, "sensitivity": 8}),
    );
    assert_eq!(
        (st.as_str(), serde_json::from_str::<Value>(&b).unwrap()),
        ("OK", json!({"wake": true, "sensitivity": 8}))
    );
    assert_eq!(
        call(&mut cl, "set.voice", "v2", &json!({"sensitivity": 11})).0,
        "INVALID_ARGUMENT"
    );
    let main = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/src/main.rs"),
    )
    .unwrap();
    assert!(!main
        .lines()
        .find(|l| l.starts_with("const ALLOWED"))
        .unwrap()
        .contains("set.voice"));
    // The shell may choose a voice and its speed, but not the cloud fallback.
    let (st, b) = call(
        &mut cl,
        "voice.choose",
        "s1",
        &json!({"voice": "", "rate": 200, "cloud_fallback": true}),
    );
    assert_eq!(
        (st.as_str(), serde_json::from_str::<Value>(&b).unwrap()),
        ("OK", json!({"voice": null, "rate": 200}))
    );
    assert!(
        !core.speech_settings().cloud_fallback,
        "the narrow call ignores the cloud fallback"
    );
    let allowed = main
        .lines()
        .find(|l| l.starts_with("const ALLOWED"))
        .unwrap();
    assert!(allowed.contains("\"voice.choose\"") && !allowed.contains("set.speech"));
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn the_correction_call_needs_a_key_like_every_effectful_call_and_changes_only_the_text() {
    let dir = tmp("polish");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let (st, _) = call(
        &mut cl,
        "text.polish",
        "",
        &json!({"text": "non lo so perche"}),
    );
    assert_ne!(
        st, "OK",
        "without a key the call is refused (the window now always sends one)"
    );
    let (st, b) = call(
        &mut cl,
        "text.polish",
        "p1",
        &json!({"text": "non lo so perche"}),
    );
    assert_eq!(st, "OK");
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(v["text"], json!("Non lo so perché"));
    assert_eq!(v["changes"][0]["to"], json!("perché"));
    svc.stop("owner");
    core.shutdown();
}

#[test]
fn the_wake_word_silences_the_assistant_even_when_it_is_too_faint_for_the_speech_detector() {
    let core = start(&tmp("wakesilence").join("d"));
    grant(&core);
    core.set_voice_settings(Some(true), Some(10)).unwrap();
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    spk.playing.store(true, Ordering::SeqCst);
    // 1300 is below the speech threshold (rms 919) and above the wake threshold at sensitivity 10.
    let script = [
        (300, Sig::Silence),
        (400, Sig::Tone(1000.0, 1300.0)),
        (600, Sig::Silence),
    ];
    let v = VoiceInput::new(core.clone(), deps(&p, frames(&script), After::Quiet, &spk));
    v.start_background().unwrap();
    let ev = collect(&v, 5, |e| matches!(e, VoiceEvent::Wake));
    assert!(ev.contains(&VoiceEvent::Wake), "{ev:?}");
    assert!(
        !spk.is_playing(),
        "the assistant is silenced as soon as it is addressed"
    );
    v.stop();
    core.shutdown();
}

#[test]
fn test_voice_001_the_global_shortcut_reaches_the_voice_input_through_the_core_and_only_with_permission(
) {
    let dir = tmp("key");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    // No voice engine installed: the key says so and does nothing.
    assert_eq!(
        call(&mut cl, "voice.press", "k0", &json!("")).0,
        "CAPABILITY_UNAVAILABLE"
    );
    assert_eq!(
        call(&mut cl, "voice.release", "k0r", &json!("")).0,
        "CAPABILITY_UNAVAILABLE"
    );
    let (p, spk) = (Arc::new(Probe::default()), Arc::new(Speaker::default()));
    spk.playing.store(true, Ordering::SeqCst);
    let v = Arc::new(VoiceInput::new(
        core.clone(),
        deps(&p, frames(&hello_jarvis()), After::Quiet, &spk),
    ));
    core.set_voice_key(v.clone());
    // An engine, but no permission for the microphone: refused, nothing opened, the assistant keeps speaking.
    assert_eq!(
        call(&mut cl, "voice.press", "k1", &json!("")).0,
        "PERMISSION_DENIED"
    );
    assert_eq!(
        (
            p.made.load(Ordering::SeqCst),
            p.opens.load(Ordering::SeqCst)
        ),
        (0, 0)
    );
    assert!(spk.is_playing());
    assert!(core
        .store()
        .log_after(0, 10_000)
        .unwrap()
        .iter()
        .any(|event| event.kind == "voice.error" && event.payload == b"{}"));
    // With the permission the key listens (and silences the assistant); the release gives the text.
    grant(&core);
    let (st, b) = call(&mut cl, "voice.press", "k2", &json!(""));
    assert_eq!((st.as_str(), b.as_str()), ("OK", "LISTENING"));
    assert!(!spk.is_playing());
    assert_eq!(
        v.next_event(Duration::from_secs(2)),
        Some(VoiceEvent::Listening)
    );
    assert!(wait(10, || p.delivered.load(Ordering::SeqCst) == 60));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(call(&mut cl, "voice.release", "k3", &json!("")).0, "OK");
    let ev = collect(&v, 3, |e| matches!(e, VoiceEvent::Stopped(_)));
    assert!(
        ev.contains(&VoiceEvent::Final("Hello jarvis".into())),
        "{ev:?}"
    );
    assert_eq!(
        (
            p.opens.load(Ordering::SeqCst),
            p.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    // The shell may send the key, nothing else about voice.
    let main = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/src/main.rs"),
    )
    .unwrap();
    let line = main
        .lines()
        .find(|l| l.starts_with("const ALLOWED"))
        .unwrap();
    assert!(line.contains("\"voice.press\"") && line.contains("\"voice.release\""));
    svc.stop("owner");
    core.shutdown();
    assert_eq!(
        Arc::strong_count(&v),
        1,
        "shutting the core down lets go of the engine"
    );
}

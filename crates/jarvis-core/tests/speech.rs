//! Voice output (REQ-VOICE-002). The real system voice is used (rendered to files, so nothing is played
//! aloud); the logic around it (queue, interruption, captions, cloud fallback and its data policy) is
//! tested with stand-in engines that record what they were given.

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_core::policy::Gate;
use jarvis_core::speech::{
    check_text, neutralize, Speech, SpeechEvent, Synth, SystemSay, Utterance, VoiceParams,
    MAX_QUEUE,
};
use jarvis_core::voice::Playback;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jspk-{}-{tag}", std::process::id()));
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

fn collect_until(
    s: &Speech,
    secs: u64,
    mut done: impl FnMut(&SpeechEvent) -> bool,
) -> Vec<SpeechEvent> {
    let t = Instant::now();
    let mut out = vec![];
    while t.elapsed() < Duration::from_secs(secs) {
        if let Some(e) = s.next_event(Duration::from_millis(50)) {
            let stop = done(&e);
            out.push(e);
            if stop {
                break;
            }
        }
    }
    out
}

/// A stand-in engine: records every (text, parameters) it was asked to speak and "speaks" for a while.
struct Fake {
    name: &'static str,
    fail: AtomicBool,
    log: Mutex<Vec<(String, VoiceParams)>>,
    ms: u64,
}

impl Fake {
    fn new(name: &'static str, ms: u64) -> Arc<Self> {
        Arc::new(Fake {
            name,
            fail: AtomicBool::new(false),
            log: Mutex::new(vec![]),
            ms,
        })
    }
    fn texts(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(t, _)| t.clone())
            .collect()
    }
}

struct Timed(Instant, u64, bool);

impl Utterance for Timed {
    fn is_playing(&mut self) -> bool {
        !self.2 && self.0.elapsed() < Duration::from_millis(self.1)
    }
    fn stop(&mut self) {
        self.2 = true;
    }
}

impl Synth for Fake {
    fn name(&self) -> &str {
        self.name
    }
    fn start(&self, text: &str, p: &VoiceParams) -> Result<Box<dyn Utterance>, JarvisError> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "engine down",
            ));
        }
        self.log.lock().unwrap().push((text.to_string(), p.clone()));
        Ok(Box::new(Timed(Instant::now(), self.ms, false)))
    }
}

fn have_say() -> bool {
    Path::new("/usr/bin/say").exists()
}

fn aiff_ok(p: &Path) -> Option<u64> {
    let b = std::fs::read(p).ok()?;
    (b.len() > 4096 && &b[0..4] == b"FORM").then_some(b.len() as u64)
}

#[test]
fn test_voice_002_the_system_voice_speaks_offline_and_its_parameters_change_the_speech() {
    if !have_say() {
        eprintln!("no system voice on this machine: skipped");
        return;
    }
    let dir = tmp("say");
    let core = start(&dir.join("d"));
    let render = |name: &str, rate: u32| -> u64 {
        let f = dir.join(name);
        let s = Speech::new(
            core.clone(),
            Arc::new(SystemSay {
                render_to: Some(f.clone()),
            }),
            None,
        );
        core.set_speech_settings(None, Some(rate), None, None, None)
            .unwrap();
        s.speak("This is a short test of the offline voice.")
            .unwrap();
        let ev = collect_until(&s, 20, |e| {
            matches!(e, SpeechEvent::Finished | SpeechEvent::Failed(_))
        });
        assert!(
            ev.contains(&SpeechEvent::Started("system".into())),
            "{ev:?}"
        );
        aiff_ok(&f).unwrap_or_else(|| panic!("no audio rendered: {ev:?}"))
    };
    let slow = render("slow.aiff", 100);
    let fast = render("fast.aiff", 300);
    assert!(
        slow as f64 > fast as f64 * 1.5,
        "slow speech is longer: {slow} against {fast} bytes"
    );
    // Pitch and expressivity are accepted by the voice and still give audio.
    core.set_speech_settings(None, Some(175), Some(10), Some(90), None)
        .unwrap();
    let f = dir.join("p.aiff");
    let s = Speech::new(
        core.clone(),
        Arc::new(SystemSay {
            render_to: Some(f.clone()),
        }),
        None,
    );
    s.speak("Pitch and expression.").unwrap();
    collect_until(&s, 20, |e| {
        matches!(e, SpeechEvent::Finished | SpeechEvent::Failed(_))
    });
    assert!(aiff_ok(&f).is_some());
    // Text that looks like an option or a speech command is just text.
    let f = dir.join("opt.aiff");
    let s = Speech::new(
        core.clone(),
        Arc::new(SystemSay {
            render_to: Some(f.clone()),
        }),
        None,
    );
    s.speak("-v nobody [[rate 900]] --help").unwrap();
    let ev = collect_until(&s, 20, |e| {
        matches!(e, SpeechEvent::Finished | SpeechEvent::Failed(_))
    });
    assert!(aiff_ok(&f).is_some(), "{ev:?}");
    assert_eq!(neutralize("a [[rate 900]] b"), "a [ [rate 900]] b");
    // No transfer was recorded: nothing left the machine.
    let n: i64 = core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM transfers", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(n, 0);
    core.shutdown();
}

#[test]
fn test_voice_002_the_system_voice_works_with_the_network_denied_by_the_operating_system() {
    if !have_say() || !Path::new("/usr/bin/sandbox-exec").exists() {
        eprintln!("no system voice or sandbox: skipped");
        return;
    }
    let f = tmp("offline").join("o.aiff");
    let out = Command::new("/usr/bin/sandbox-exec")
        .args([
            "-p",
            "(version 1)(allow default)(deny network*)",
            "/usr/bin/say",
            "-o",
        ])
        .arg(&f)
        .args(["-r", "200", "Offline speech with the network denied."])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        aiff_ok(&f).is_some(),
        "audio was produced with every network call denied"
    );
}

#[test]
fn parameters_are_validated_and_text_must_be_plain() {
    let ok = VoiceParams::default();
    assert!(ok.validate().is_ok());
    for bad in [
        VoiceParams {
            rate_wpm: 79,
            ..ok.clone()
        },
        VoiceParams {
            rate_wpm: 401,
            ..ok.clone()
        },
        VoiceParams {
            pitch: 101,
            ..ok.clone()
        },
        VoiceParams {
            expressivity: 101,
            ..ok.clone()
        },
        VoiceParams {
            voice: Some(String::new()),
            ..ok.clone()
        },
        VoiceParams {
            voice: Some("a;rm -rf".into()),
            ..ok.clone()
        },
        VoiceParams {
            voice: Some("x".repeat(65)),
            ..ok.clone()
        },
    ] {
        assert!(bad.validate().is_err(), "{bad:?}");
    }
    assert!(VoiceParams {
        voice: Some("Eddy (English (US))".into()),
        ..ok
    }
    .validate()
    .is_ok());
    for t in ["", "   ", "bell\u{7}", &"x".repeat(4001)] {
        assert!(check_text(t).is_err(), "{t:?}");
    }
    assert!(check_text("two\nlines are fine").is_ok());
    // The engine itself refuses bad input before any process is started.
    let say = SystemSay { render_to: None };
    assert!(say
        .start(
            "fine",
            &VoiceParams {
                rate_wpm: 1000,
                ..VoiceParams::default()
            }
        )
        .is_err());
    assert!(say.start("bell\u{7}", &VoiceParams::default()).is_err());
    assert!(say
        .start(
            "fine",
            &VoiceParams {
                voice: Some("a;b".into()),
                ..VoiceParams::default()
            }
        )
        .is_err());
    let core = start(&tmp("params").join("d"));
    assert!(core
        .set_speech_settings(None, Some(79), None, None, None)
        .is_err());
    assert_eq!(
        core.speech_settings().params.rate_wpm,
        175,
        "a refused change changes nothing"
    );
    core.set_speech_settings(Some("Alex"), Some(220), Some(30), Some(70), Some(false))
        .unwrap();
    let s = core.speech_settings();
    assert_eq!(
        (
            s.params.voice.as_deref(),
            s.params.rate_wpm,
            s.params.pitch,
            s.params.expressivity,
            s.cloud_fallback
        ),
        (Some("Alex"), 220, 30, 70, false)
    );
    core.set_speech_settings(Some(""), None, None, None, None)
        .unwrap();
    assert_eq!(core.speech_settings().params.voice, None);
    core.shutdown();
}

#[test]
fn what_is_spoken_is_spoken_in_order_with_the_owners_parameters_and_captioned() {
    let core = start(&tmp("order").join("d"));
    core.set_speech_settings(Some("Alex"), Some(250), Some(20), Some(80), None)
        .unwrap();
    let eng = Fake::new("local", 80);
    let s = Speech::new(core.clone(), eng.clone(), None);
    for t in ["one", "two", "three"] {
        s.speak(t).unwrap();
    }
    assert!(wait(10, || eng.texts().len() == 3 && !s.is_playing()));
    assert_eq!(eng.texts(), vec!["one", "two", "three"]);
    let p = eng.log.lock().unwrap()[0].1.clone();
    assert_eq!(
        (p.voice.as_deref(), p.rate_wpm, p.pitch, p.expressivity),
        (Some("Alex"), 250, 20, 80)
    );
    // Every sentence also arrived as a caption, in order, and each one started on the engine.
    let mut caps = vec![];
    let mut started = 0;
    while let Some(e) = s.next_event(Duration::from_millis(150)) {
        match e {
            SpeechEvent::Caption(t) => caps.push(t),
            SpeechEvent::Started(n) if n == "local" => started += 1,
            _ => {}
        }
    }
    assert_eq!(
        (caps, started),
        (vec!["one".to_string(), "two".into(), "three".into()], 3)
    );
    // The queue is bounded.
    let eng = Fake::new("slow", 60_000);
    let s = Speech::new(core.clone(), eng, None);
    s.speak("first").unwrap();
    assert!(wait(5, || s.pending() == 0));
    for i in 0..MAX_QUEUE {
        s.speak(&format!("q{i}")).unwrap();
    }
    assert_eq!(
        s.speak("one too many").unwrap_err().code,
        ErrorCode::ResourceExhausted
    );
    assert!(s.speak("").is_err());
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
fn test_voice_002_interrupting_stops_the_speech_and_forgets_what_was_waiting() {
    let core = start(&tmp("stop").join("d"));
    let eng = Fake::new("local", 60_000);
    let s = Speech::new(core.clone(), eng.clone(), None);
    s.speak("a long answer").unwrap();
    s.speak("and another").unwrap();
    assert!(wait(5, || eng.texts().len() == 1));
    assert!(s.is_playing());
    let t = Instant::now();
    s.stop();
    // 100 ms on the reference machine; shared CI runners are slower (the voice-input interruption test
    // uses the same 500 ms bound when `CI` is set). The speech must be stopped by the time `stop` returns.
    let bound = if std::env::var_os("CI").is_some() {
        500
    } else {
        100
    };
    assert!(!s.is_playing(), "stop must return with the speech stopped");
    assert!(
        t.elapsed() < Duration::from_millis(bound),
        "stop took {:?}",
        t.elapsed()
    );
    assert_eq!(s.pending(), 0);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        eng.texts(),
        vec!["a long answer"],
        "the waiting sentence is never spoken"
    );
    let ev = collect_until(&s, 2, |e| matches!(e, SpeechEvent::Stopped));
    assert!(ev.contains(&SpeechEvent::Stopped));
    // Stopping when nothing is playing says nothing.
    s.stop();
    assert!(s.next_event(Duration::from_millis(200)).is_none());
    // And a real system voice process is killed (rendered to a file, so nothing is played aloud).
    if have_say() {
        let f = tmp("stop-say").join("long.aiff");
        let s = Speech::new(
            core.clone(),
            Arc::new(SystemSay { render_to: Some(f) }),
            None,
        );
        core.set_speech_settings(None, Some(80), None, None, None)
            .unwrap();
        s.speak(&"the quick brown fox jumps over the lazy dog ".repeat(90))
            .unwrap();
        assert!(wait(5, || s.is_playing()));
        s.stop();
        assert!(!s.is_playing());
    }
    core.shutdown();
}

#[test]
fn cloud_voice_is_off_by_default_and_never_gets_sensitive_text() {
    let core = start(&tmp("cloud").join("d"));
    let local = Fake::new("local", 20);
    let cloud = Fake::new("cloudvoice", 20);
    local.fail.store(true, Ordering::SeqCst);
    let s = Speech::new(core.clone(), local.clone(), Some(cloud.clone()));
    let transfers = || -> i64 {
        core.store()
            .read(|c| c.query_row("SELECT COUNT(*) FROM transfers", [], |r| r.get(0)))
            .unwrap()
    };
    let say = |t: &str| -> Vec<SpeechEvent> {
        s.speak(t).unwrap();
        collect_until(&s, 5, |e| {
            matches!(e, SpeechEvent::Started(_) | SpeechEvent::Failed(_))
        })
    };
    // Off by default: the local voice failed, so the sentence is captioned and not spoken, nothing sent.
    let ev = say("Good morning.");
    assert!(
        ev.contains(&SpeechEvent::Caption("Good morning.".into()))
            && matches!(ev.last(), Some(SpeechEvent::Failed(_))),
        "{ev:?}"
    );
    assert_eq!((cloud.texts().len(), transfers()), (0, 0));
    // Allowed by the owner: plain text goes, and the transfer is recorded without the text.
    core.set_speech_settings(None, None, None, None, Some(true))
        .unwrap();
    let ev = say("Good morning.");
    assert!(
        ev.contains(&SpeechEvent::Started("cloudvoice".into())),
        "{ev:?}"
    );
    assert_eq!(
        (cloud.texts(), transfers()),
        (vec!["Good morning.".to_string()], 1)
    );
    let dest: String = core
        .store()
        .read(|c| c.query_row("SELECT destination FROM transfers", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(dest, "cloud:cloudvoice");
    // Restricted text (a key built at runtime) and confidential text (an address) never leave.
    let secret = format!("The key is {}{}", "AKIA", "IOSFODNN7EXAMPLE");
    let personal = "Send it to someone.private@example.org please.";
    for t in [secret.as_str(), personal] {
        let ev = say(t);
        assert!(
            matches!(ev.last(), Some(SpeechEvent::Failed(_))),
            "{t}: {ev:?}"
        );
        assert!(
            ev.contains(&SpeechEvent::Caption(t.to_string())),
            "still captioned"
        );
    }
    assert_eq!(
        (cloud.texts().len(), transfers()),
        (1, 1),
        "nothing sensitive reached the cloud voice"
    );
    // With a working local voice the cloud voice is not used at all, even when allowed.
    local.fail.store(false, Ordering::SeqCst);
    let ev = say("Local is fine.");
    assert!(ev.contains(&SpeechEvent::Started("local".into())));
    assert_eq!(cloud.texts().len(), 1);
    core.shutdown();
}

#[test]
fn the_log_records_that_speech_happened_and_never_what_was_said() {
    let dir = tmp("log");
    let data = dir.join("d");
    let core = start(&data);
    let eng = Fake::new("local", 10);
    let s = Speech::new(core.clone(), eng, None);
    s.speak("a distinctive sentence about violet otters")
        .unwrap();
    collect_until(&s, 5, |e| matches!(e, SpeechEvent::Finished));
    let ev: Vec<(String, String)> = core
        .store()
        .log_after(0, 1000)
        .unwrap()
        .into_iter()
        .map(|e| (e.kind, String::from_utf8_lossy(&e.payload).into_owned()))
        .collect();
    let started = ev
        .iter()
        .find(|(k, _)| k == "speech.started")
        .expect("recorded");
    assert!(started.1.contains("\"chars\":42"), "{started:?}");
    assert!(ev.iter().all(|(_, p)| !p.contains("otters")));
    drop(s);
    core.shutdown();
    let mut all = std::fs::read(data.join("jarvis.db")).unwrap();
    if let Ok(w) = std::fs::read(data.join("jarvis.db-wal")) {
        all.extend(w);
    }
    assert!(!all.windows(6).any(|w| w == b"otters"));
}

#[test]
fn the_assistants_speech_stops_when_the_owner_speaks_over_it() {
    // The speaker is the playback the voice input watches: speech over speech stops it.
    use jarvis_core::audio::AudioFrame;
    use jarvis_core::capture::{CaptureSource, Poll};
    use jarvis_core::voice::{Deps, ToneWake, ToneWords, VoiceInput};
    struct Mic(std::collections::VecDeque<Vec<u8>>);
    impl CaptureSource for Mic {
        fn open(&mut self) -> Result<(), JarvisError> {
            Ok(())
        }
        fn poll(&mut self, wait: Duration) -> Poll {
            std::thread::sleep(Duration::from_millis(10).min(wait));
            self.0.pop_front().map_or(Poll::Idle, Poll::Frame)
        }
        fn close(&mut self) {}
    }
    let core = start(&tmp("both").join("d"));
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    core.set_voice_settings(Some(true), None).unwrap();
    let speech = Arc::new(Speech::new(core.clone(), Fake::new("local", 60_000), None));
    speech.speak("a very long answer").unwrap();
    assert!(wait(5, || speech.is_playing()));
    let frames: Vec<Vec<u8>> = (0..80u64)
        .map(|i| {
            let loud = i >= 30;
            let samples = (0..160)
                .map(|n| {
                    if loud {
                        (8000.0
                            * (2.0 * std::f64::consts::PI * 400.0 * (i * 160 + n) as f64
                                / 16_000.0)
                                .sin()) as i16
                    } else {
                        3
                    }
                })
                .collect();
            AudioFrame {
                seq: i,
                t_ms: i * 10,
                rate: 16_000,
                samples,
            }
            .encode()
        })
        .collect();
    let v = VoiceInput::new(
        core.clone(),
        Deps {
            source: Box::new(move || Box::new(Mic(frames.clone().into()))),
            detector: Box::new(|s| Box::new(ToneWake::new(s))),
            recognizer: Box::new(|| Ok(Box::new(ToneWords::default()))),
            sink: speech.clone(),
            no_speech: Duration::from_millis(500),
        },
    );
    v.start_background().unwrap();
    assert!(
        wait(5, || !speech.is_playing()),
        "the owner's voice silenced the assistant"
    );
    v.stop();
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
fn the_owner_sets_the_voice_over_ipc_and_the_shell_cannot() {
    let dir = tmp("ipc");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let (_, b) = call(&mut cl, "get.speech", "", &json!(""));
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(
        (v["rate"].clone(), v["cloud_fallback"].clone()),
        (json!(175), json!(false))
    );
    let (st, b) = call(
        &mut cl,
        "set.speech",
        "s1",
        &json!({"voice": "Alex", "rate": 210, "cloud_fallback": true}),
    );
    assert_eq!(st, "OK", "{b}");
    assert_eq!(serde_json::from_str::<Value>(&b).unwrap()["rate"], 210);
    assert_eq!(
        call(&mut cl, "set.speech", "s2", &json!({"rate": 1000})).0,
        "INVALID_ARGUMENT"
    );
    assert_eq!(
        call(&mut cl, "set.speech", "s3", &json!({"voice": "a;b"})).0,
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
        .contains("set.speech"));
    svc.stop("owner");
    core.shutdown();
}

/// An engine that takes a while to start (a voice that loads), and remembers whether its utterance was
/// stopped.
struct Slow {
    entered: AtomicBool,
    stopped: Arc<AtomicBool>,
}

struct Flag(Arc<AtomicBool>);

impl Utterance for Flag {
    fn is_playing(&mut self) -> bool {
        !self.0.load(Ordering::SeqCst)
    }
    fn stop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Synth for Slow {
    fn name(&self) -> &str {
        "slow"
    }
    fn start(&self, _t: &str, _p: &VoiceParams) -> Result<Box<dyn Utterance>, JarvisError> {
        self.entered.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(400));
        Ok(Box::new(Flag(self.stopped.clone())))
    }
}

#[test]
fn a_stop_that_comes_while_a_voice_is_still_starting_wins() {
    let core = start(&tmp("race").join("d"));
    let eng = Arc::new(Slow {
        entered: AtomicBool::new(false),
        stopped: Arc::new(AtomicBool::new(false)),
    });
    let s = Speech::new(core.clone(), eng.clone(), None);
    s.speak("this must not be spoken").unwrap();
    assert!(wait(5, || eng.entered.load(Ordering::SeqCst)));
    s.stop();
    std::thread::sleep(Duration::from_millis(700));
    assert!(
        eng.stopped.load(Ordering::SeqCst),
        "the utterance that was starting is stopped as soon as it exists"
    );
    assert!(!s.is_playing());
    let mut started = false;
    while let Some(e) = s.next_event(Duration::from_millis(100)) {
        started |= matches!(e, SpeechEvent::Started(_));
    }
    assert!(!started, "and it is never reported as speaking");
    core.shutdown();
}

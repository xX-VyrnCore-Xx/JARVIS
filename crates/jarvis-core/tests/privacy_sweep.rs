//! One sweep across everything that hears, sees or speaks (REQ-PRIVACY-002, REQ-VOICE-003,
//! REQ-AMBIENT-ASSISTANT-002): a core with encryption at rest runs an audio session, a screen session
//! with secrets in it, a voice turn and a spoken answer, and afterwards every file the core wrote is
//! searched for the canaries. A control run without encryption proves the search can find them.

use jarvis_contracts::JarvisError;
use jarvis_core::audio::{AudioFrame, AudioSession};
use jarvis_core::capture::{CaptureSource, Poll};
use jarvis_core::policy::Gate;
use jarvis_core::screen::{Content, Element, ScreenFrame, ScreenSession};
use jarvis_core::speech::{Speech, Synth, Utterance, VoiceParams};
use jarvis_core::voice::{Deps, Playback, ToneWake, ToneWords, VoiceEvent, VoiceInput};
use jarvis_core::{Core, CoreConfig};
use jarvis_privacy::at_rest::ObjectKeys;
use jarvis_privacy::keystore::MemoryKeyStore;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/jswp-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn wait(s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// A script of encoded frames, then the end.
struct Script(VecDeque<Vec<u8>>, Option<Arc<AtomicUsize>>, bool);
impl CaptureSource for Script {
    fn open(&mut self) -> Result<(), JarvisError> {
        Ok(())
    }
    fn poll(&mut self, _w: Duration) -> Poll {
        std::thread::sleep(Duration::from_millis(2));
        match self.0.pop_front() {
            Some(f) => {
                if let Some(c) = &self.1 {
                    c.fetch_add(1, Ordering::SeqCst);
                }
                Poll::Frame(f)
            }
            // A microphone that is held open stays quiet; a finite capture ends.
            None if self.2 => {
                std::thread::sleep(_w);
                Poll::Idle
            }
            None => Poll::End,
        }
    }
    fn close(&mut self) {}
}

struct Voice;
struct Speaking(Instant);
impl Utterance for Speaking {
    fn is_playing(&mut self) -> bool {
        self.0.elapsed() < Duration::from_millis(50)
    }
    fn stop(&mut self) {}
}
impl Synth for Voice {
    fn name(&self) -> &str {
        "local"
    }
    fn start(&self, _: &str, _: &VoiceParams) -> Result<Box<dyn Utterance>, JarvisError> {
        Ok(Box::new(Speaking(Instant::now())))
    }
}

const AUDIO: [i16; 4] = [0x5A5B, 0x1C1D, 0x2E2F, 0x3A3B];
const SECURE: &str = "hunter2-correct-horse-8841";
const VAULT: &str = "vault-master-phrase-3392";
const PAGE: &str = "violet-heron-5521";
const SAID: &str = "hello jarvis";

fn audio_pattern() -> Vec<u8> {
    AUDIO.iter().flat_map(|s| s.to_le_bytes()).collect()
}

fn files_contain(dir: &Path, needle: &[u8]) -> Vec<PathBuf> {
    let mut hits = vec![];
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if std::fs::read(&p).is_ok_and(|b| b.windows(needle.len()).any(|w| w == needle))
            {
                hits.push(p);
            }
        }
    }
    hits
}

fn run_everything(tag: &str, encrypted: bool) -> PathBuf {
    let data = tmp(tag).join("d");
    let mut c = CoreConfig::new(&data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    if encrypted {
        core.store().set_cipher(Arc::new(
            ObjectKeys::open(Arc::new(MemoryKeyStore::default())).unwrap(),
        ));
    }
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    core.set_permission("screen", "*", "grant", None).unwrap();
    // 1. Audio: raw audio is read and discarded.
    let marked: Vec<Vec<u8>> = (0..60u64)
        .map(|i| {
            AudioFrame {
                seq: i,
                t_ms: i * 10,
                rate: 16_000,
                samples: AUDIO.iter().cycle().take(160).copied().collect(),
            }
            .encode()
        })
        .collect();
    let s = AudioSession::start(
        &core,
        Box::new(Script(marked.into(), None, false)),
        64,
        30_000,
    )
    .unwrap();
    assert!(wait(10, || s.finished()));
    assert!(!s.read(100).is_empty());
    s.wait().unwrap();
    // 2. Screen: secrets in a secure field, a denied application and ordinary page text.
    let els = |v: &[(&str, &str)]| {
        Content::Text(
            v.iter()
                .map(|(r, t)| Element {
                    role: (*r).into(),
                    value: (*t).into(),
                })
                .collect(),
        )
    };
    let frames = [
        ScreenFrame {
            seq: 0,
            t_ms: 0,
            app: "com.example.bank".into(),
            title: "Account".into(),
            content: els(&[("AXSecureTextField", SECURE), ("AXStaticText", PAGE)]),
        },
        ScreenFrame {
            seq: 1,
            t_ms: 1,
            app: "com.1password.1password".into(),
            title: "Vault".into(),
            content: els(&[("AXStaticText", VAULT)]),
        },
    ];
    let t = core.screen_consent("display").unwrap();
    let s = ScreenSession::start(
        &core,
        Box::new(Script(
            frames.iter().map(ScreenFrame::encode).collect(),
            None,
            false,
        )),
        "display",
        &t,
        30_000,
    )
    .unwrap();
    assert!(wait(10, || s.finished()));
    let got = s.read(10);
    assert_eq!(got.len(), 1, "the password manager frame was dropped");
    let Content::Text(e) = &got[0].content else {
        panic!()
    };
    assert_eq!(
        (e[0].value.as_str(), e[1].value.as_str()),
        ("", PAGE),
        "the page text is data for the caller, the secure field is blank"
    );
    s.wait().unwrap();
    // 3. A voice turn and a spoken answer.
    let project = core.create_project("Sweep").unwrap();
    let speech = Arc::new(Speech::new(core.clone(), Arc::new(Voice), None));
    core.set_speaker(speech.clone());
    let delivered = Arc::new(AtomicUsize::new(0));
    let d2 = delivered.clone();
    let tone: Vec<Vec<u8>> = (0..60u64)
        .map(|i| {
            let hz = if i < 30 { 400.0 } else { 600.0 };
            let samples = (0..160)
                .map(|n| {
                    (8000.0
                        * (2.0 * std::f64::consts::PI * hz * (i * 160 + n) as f64 / 16_000.0).sin())
                        as i16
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
            source: Box::new(move || Box::new(Script(tone.clone().into(), Some(d2.clone()), true))),
            detector: Box::new(|s| Box::new(ToneWake::new(s))),
            recognizer: Box::new(|| Ok(Box::new(ToneWords::default()))),
            sink: speech.clone() as Arc<dyn Playback>,
            no_speech: Duration::from_secs(5),
        },
    );
    v.press().unwrap();
    assert!(wait(10, || delivered.load(Ordering::SeqCst) == 60));
    std::thread::sleep(Duration::from_millis(150));
    v.release();
    let mut heard = String::new();
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        if let Some(VoiceEvent::Final(f)) = v.next_event(Duration::from_millis(100)) {
            heard = f;
            break;
        }
    }
    assert_eq!(heard, SAID);
    core.converse(&project, None, &heard, true).unwrap();
    assert!(wait(5, || core.captions(0)["captions"]
        .as_array()
        .is_some_and(|c| !c.is_empty())));
    // The conversation really is there for the owner (the control for the search below).
    let view = core.project_view(&project).unwrap().to_string();
    assert!(view.contains(SAID));
    drop(v);
    drop(speech);
    core.shutdown();
    data
}

#[test]
fn test_privacy_002_nothing_heard_seen_or_said_is_left_readable_on_disk() {
    let data = run_everything("encrypted", true);
    for (name, needle) in [
        ("raw audio", audio_pattern()),
        ("a secure field", SECURE.as_bytes().to_vec()),
        ("a password manager's window", VAULT.as_bytes().to_vec()),
        ("what was on the page", PAGE.as_bytes().to_vec()),
        ("what the owner said", SAID.as_bytes().to_vec()),
        ("what was answered", b"You said".to_vec()),
        (
            "what was answered by the default model",
            b"No language model".to_vec(),
        ),
    ] {
        let hits = files_contain(&data, &needle);
        assert!(hits.is_empty(), "{name} was written in the clear: {hits:?}");
    }
}

#[test]
fn the_search_can_find_things_so_an_empty_result_means_something() {
    // The same run without encryption at rest: the conversation (which the owner is meant to keep) is
    // stored as written, and the search finds it. Audio, screen and secrets are still nowhere, because
    // they are never stored at all.
    let data = run_everything("plain", false);
    assert!(
        !files_contain(&data, SAID.as_bytes()).is_empty(),
        "the search must be able to find a stored conversation"
    );
    for (name, needle) in [
        ("raw audio", audio_pattern()),
        ("a secure field", SECURE.as_bytes().to_vec()),
        ("a password manager's window", VAULT.as_bytes().to_vec()),
        ("what was on the page", PAGE.as_bytes().to_vec()),
    ] {
        assert!(
            files_contain(&data, &needle).is_empty(),
            "{name} was stored"
        );
    }
}

//! Conversation turns, captions and the spoken/thinking state (REQ-UX-001, REQ-UX-003 voice
//! alternatives). Real core and database; the language model, the voice and the microphone are stand-ins.

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_core::audio::AudioFrame;
use jarvis_core::capture::{CaptureSource, Poll};
use jarvis_core::converse::{Responder, MAX_CAPTIONS};
use jarvis_core::policy::Gate;
use jarvis_core::speech::{Speech, SpeechEvent, Synth, Utterance, VoiceParams};
use jarvis_core::voice::{Deps, Playback, ToneWake, ToneWords, VoiceEvent, VoiceInput};
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = PathBuf::from(format!("/tmp/jcnv-{}-{tag}", std::process::id()));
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

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn snap(core: &Core) -> Value {
    serde_json::from_str(&jarvis_core::api::snapshot(core).unwrap()).unwrap()
}

fn messages(core: &Core, project: &str) -> Vec<(String, String)> {
    let v = core.project_view(project).unwrap();
    v["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|c| c["messages"].as_array().unwrap().clone())
        .map(|m| {
            (
                m["role"].as_str().unwrap().to_string(),
                m["body"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

struct Echo;
impl Responder for Echo {
    fn respond(&self, text: &str) -> Result<String, JarvisError> {
        Ok(format!("You said: {text}"))
    }
}

struct Slow(Arc<AtomicBool>);
impl Responder for Slow {
    fn respond(&self, _: &str) -> Result<String, JarvisError> {
        while !self.0.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok("done thinking".into())
    }
}

struct Broken;
impl Responder for Broken {
    fn respond(&self, _: &str) -> Result<String, JarvisError> {
        Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            "the model is gone",
        ))
    }
}

#[test]
fn a_turn_keeps_both_sides_as_text_and_the_default_answer_is_honest() {
    let core = start(&tmp("turn").join("d"));
    let p = core.create_project("Talk").unwrap();
    let r = core
        .converse(&p, None, "What is on my list?", false)
        .unwrap();
    assert_eq!(r["spoken"], json!(false));
    assert!(
        r["reply"]
            .as_str()
            .unwrap()
            .contains("No language model is installed"),
        "{r}"
    );
    assert_eq!(
        messages(&core, &p),
        vec![
            ("user".to_string(), "What is on my list?".to_string()),
            ("assistant".into(), r["reply"].as_str().unwrap().into())
        ]
    );
    // A second turn continues the same conversation, with a responder that is installed.
    core.set_responder(Arc::new(Echo));
    let conv = r["conversation"].as_str().unwrap().to_string();
    let r2 = core.converse(&p, Some(&conv), "hello", false).unwrap();
    assert_eq!(r2["conversation"].as_str().unwrap(), conv);
    assert_eq!(messages(&core, &p).len(), 4);
    assert_eq!(messages(&core, &p)[3].1, "You said: hello");
    core.shutdown();
}

#[test]
fn bad_turns_are_refused_and_a_failing_model_never_loses_what_the_owner_said() {
    let core = start(&tmp("bad").join("d"));
    let p = core.create_project("Talk").unwrap();
    for t in ["", "   ", "bell\u{7}", &"x".repeat(4001)] {
        assert_eq!(
            core.converse(&p, None, t, false).unwrap_err().code,
            ErrorCode::InvalidArgument,
            "{t:?}"
        );
    }
    let key = format!("my key is {}{}", "AKIA", "IOSFODNN7EXAMPLE");
    assert!(
        core.converse(&p, None, &key, false).is_err(),
        "secret material is not stored"
    );
    assert!(core.converse("nope", None, "hi", false).is_err());
    assert!(
        messages(&core, &p).is_empty(),
        "refused turns leave nothing"
    );
    core.set_responder(Arc::new(Broken));
    let e = core
        .converse(&p, None, "are you there?", false)
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    assert_eq!(
        messages(&core, &p),
        vec![("user".to_string(), "are you there?".to_string())],
        "the question is kept, there is no made-up answer"
    );
    assert!(!core.thinking(), "and nothing is left looking busy");
    core.shutdown();
}

#[test]
fn the_snapshot_says_when_the_assistant_is_thinking() {
    let core = start(&tmp("think").join("d"));
    let p = core.create_project("Talk").unwrap();
    let go = Arc::new(AtomicBool::new(false));
    core.set_responder(Arc::new(Slow(go.clone())));
    assert_eq!(
        snap(&core)["speech"],
        json!({"speaking": false, "thinking": false})
    );
    let (c2, p2) = (core.clone(), p.clone());
    let h = std::thread::spawn(move || c2.converse(&p2, None, "think about it", false));
    assert!(wait(5, || snap(&core)["speech"]["thinking"] == json!(true)));
    go.store(true, Ordering::SeqCst);
    h.join().unwrap().unwrap();
    assert_eq!(snap(&core)["speech"]["thinking"], json!(false));
    core.shutdown();
}

struct Fake {
    log: Mutex<Vec<String>>,
    /// How long the next utterance lasts. A slow CI machine can pause a test thread for longer than a
    /// short voice, so the long answer below is made to last until `stop()` ends it.
    ms: AtomicU64,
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
        "local"
    }
    fn start(&self, t: &str, _: &VoiceParams) -> Result<Box<dyn Utterance>, JarvisError> {
        self.log.lock().unwrap().push(t.to_string());
        Ok(Box::new(Timed(
            Instant::now(),
            self.ms.load(Ordering::SeqCst),
            false,
        )))
    }
}

#[test]
fn test_ux_003_everything_spoken_is_captioned_and_the_speaking_state_follows_the_voice() {
    let core = start(&tmp("speak").join("d"));
    let p = core.create_project("Talk").unwrap();
    core.set_responder(Arc::new(Echo));
    let eng = Arc::new(Fake {
        log: Mutex::new(vec![]),
        ms: AtomicU64::new(1_500),
    });
    let speech = Arc::new(Speech::new(core.clone(), eng.clone(), None));
    core.set_speaker(speech.clone());
    let r = core
        .converse(&p, None, "good morning violet-otter-4471", true)
        .unwrap();
    assert_eq!(r["spoken"], json!(true));
    // While it is spoken: the snapshot says so, and the caption holds the words.
    assert!(wait(5, || snap(&core)["speech"]["speaking"] == json!(true)));
    let caps = core.captions(0);
    assert_eq!(
        caps["captions"][0]["text"],
        json!("You said: good morning violet-otter-4471")
    );
    assert!(
        wait(5, || snap(&core)["speech"]["speaking"] == json!(false)),
        "and clears when the voice is done"
    );
    assert_eq!(eng.log.lock().unwrap().len(), 1);
    // The text alternative: the answer is in the conversation too, whether or not it was heard.
    assert_eq!(
        messages(&core, &p)[1],
        (
            "assistant".to_string(),
            "You said: good morning violet-otter-4471".to_string()
        )
    );
    // A turn that did not ask for speech stays silent even though a speaker is installed.
    let before = eng.log.lock().unwrap().len();
    let r = core.converse(&p, None, "typed, not spoken", false).unwrap();
    assert_eq!(r["spoken"], json!(false));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        eng.log.lock().unwrap().len(),
        before,
        "nothing was said aloud"
    );
    // Interrupting clears the state at once.
    eng.ms.store(60_000, Ordering::SeqCst);
    speech.speak("a long answer").unwrap();
    assert!(wait(5, || snap(&core)["speech"]["speaking"] == json!(true)));
    speech.stop();
    assert_eq!(snap(&core)["speech"]["speaking"], json!(false));
    // Without a speaker nothing is spoken, and the text is still there.
    core.clear_speaker();
    let r = core.converse(&p, None, "quiet please", true).unwrap();
    assert_eq!(r["spoken"], json!(false));
    // The log records that speech and conversation happened, never the words.
    let ev: Vec<String> = core
        .store()
        .log_after(0, 1000)
        .unwrap()
        .into_iter()
        .filter(|e| {
            [
                "conversation.turn",
                "speech.started",
                "speech.finished",
                "speech.stopped",
            ]
            .contains(&e.kind.as_str())
        })
        .map(|e| format!("{}{}", e.kind, String::from_utf8_lossy(&e.payload)))
        .collect();
    assert!(
        ev.iter().any(|e| e.starts_with("speech.finished"))
            && ev.iter().any(|e| e.starts_with("speech.stopped"))
            && ev.iter().any(|e| e.starts_with("conversation.turn")),
        "{ev:?}"
    );
    assert!(
        ev.iter()
            .all(|e| !e.contains("otter") && !e.contains("morning")),
        "{ev:?}"
    );
    drop(speech);
    core.shutdown();
}

#[test]
fn captions_are_a_short_list_read_after_a_position() {
    let core = start(&tmp("caps").join("d"));
    for i in 0..(MAX_CAPTIONS + 5) {
        core.push_caption(&format!("line {i}"));
    }
    let all = core.captions(0);
    assert_eq!(
        all["captions"].as_array().unwrap().len(),
        MAX_CAPTIONS,
        "only the latest are kept"
    );
    assert_eq!(all["last"], json!(MAX_CAPTIONS + 5));
    assert_eq!(all["captions"][0]["text"], json!("line 5"));
    let recent = core.captions((MAX_CAPTIONS + 3) as u64);
    assert_eq!(recent["captions"].as_array().unwrap().len(), 2);
    assert!(core.captions(1_000)["captions"]
        .as_array()
        .unwrap()
        .is_empty());
    core.shutdown();
}

struct Mic(
    std::collections::VecDeque<Vec<u8>>,
    Arc<std::sync::atomic::AtomicUsize>,
);
impl CaptureSource for Mic {
    fn open(&mut self) -> Result<(), JarvisError> {
        Ok(())
    }
    fn poll(&mut self, wait: Duration) -> Poll {
        std::thread::sleep(Duration::from_millis(10).min(wait));
        self.0.pop_front().map_or(Poll::Idle, |f| {
            self.1.fetch_add(1, Ordering::SeqCst);
            Poll::Frame(f)
        })
    }
    fn close(&mut self) {}
}

#[test]
fn test_ux_001_a_voice_turn_goes_from_the_key_to_a_spoken_answer_and_a_written_one() {
    let core = start(&tmp("voiceturn").join("d"));
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
    let p = core.create_project("Talk").unwrap();
    core.set_responder(Arc::new(Echo));
    let speech = Arc::new(Speech::new(
        core.clone(),
        Arc::new(Fake {
            log: Mutex::new(vec![]),
            ms: AtomicU64::new(100),
        }),
        None,
    ));
    core.set_speaker(speech.clone());
    // "hello" then "jarvis" as two tones, 300 ms each.
    let frames: Vec<Vec<u8>> = (0..60u64)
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
    let delivered = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let delivered2 = delivered.clone();
    let v = VoiceInput::new(
        core.clone(),
        Deps {
            source: Box::new(move || Box::new(Mic(frames.clone().into(), delivered2.clone()))),
            detector: Box::new(|s| Box::new(ToneWake::new(s))),
            recognizer: Box::new(|| Ok(Box::new(ToneWords::default()))),
            sink: speech.clone() as Arc<dyn Playback>,
            no_speech: Duration::from_secs(5),
        },
    );
    v.press().unwrap();
    assert_eq!(
        v.next_event(Duration::from_secs(2)),
        Some(VoiceEvent::Listening)
    );
    // The snapshot is published a moment after the event, and a loaded machine stretches that.
    assert!(
        wait(10, || snap(&core)["capture"]["active"][0]["kind"]
            == json!("microphone")),
        "the snapshot shows the microphone is open"
    );
    // Wait for the frames themselves: a slow machine stretches the pacing.
    assert!(wait(10, || delivered.load(Ordering::SeqCst) == 60));
    std::thread::sleep(Duration::from_millis(100));
    v.release();
    let mut heard = String::new();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(5) {
        if let Some(VoiceEvent::Final(f)) = v.next_event(Duration::from_millis(100)) {
            heard = f;
            break;
        }
    }
    assert_eq!(heard, "Hello jarvis");
    let r = core.converse(&p, None, &heard, true).unwrap();
    assert_eq!(r["reply"], json!("You said: Hello jarvis"));
    assert!(wait(5, || core.captions(0)["captions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["text"] == json!("You said: Hello jarvis"))));
    assert_eq!(
        messages(&core, &p),
        vec![
            ("user".to_string(), "Hello jarvis".to_string()),
            ("assistant".into(), "You said: Hello jarvis".into())
        ],
        "the voice turn is written down"
    );
    assert!(wait(5, || matches!(
        speech.next_event(Duration::from_millis(50)),
        Some(SpeechEvent::Finished)
    )));
    drop(v);
    drop(speech);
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
fn the_window_can_talk_and_read_captions_over_ipc_with_the_usual_guarantees() {
    let dir = tmp("ipc");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let p = core.create_project("Talk").unwrap();
    core.set_responder(Arc::new(Echo));
    let (st, b) = call(
        &mut cl,
        "conversation.say",
        "c1",
        &json!({"project": p, "text": "hi there"}),
    );
    assert_eq!(st, "OK", "{b}");
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!(v["reply"], json!("You said: hi there"));
    let (_, again) = call(
        &mut cl,
        "conversation.say",
        "c1",
        &json!({"project": p, "text": "hi there"}),
    );
    assert_eq!(
        again, b,
        "a retry with the same key returns the first answer and does not ask the model twice"
    );
    assert_eq!(messages(&core, &p).len(), 2);
    assert_eq!(
        call(
            &mut cl,
            "conversation.say",
            "c2",
            &json!({"project": p, "text": ""})
        )
        .0,
        "INVALID_ARGUMENT"
    );
    core.push_caption("something spoken");
    let (st, b) = call(&mut cl, "get.captions", "", &json!("0"));
    assert_eq!(st, "OK");
    assert_eq!(
        serde_json::from_str::<Value>(&b).unwrap()["captions"][0]["text"],
        json!("something spoken")
    );
    let main = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/src/main.rs"),
    )
    .unwrap();
    let line = main
        .lines()
        .find(|l| l.starts_with("const ALLOWED"))
        .unwrap();
    assert!(line.contains("\"get.captions\"") && line.contains("\"conversation.say\""));
    svc.stop("owner");
    core.shutdown();
}

/// Stand-in model that records the history it was given and answers with a very long text.
struct Long(Mutex<Vec<(String, String)>>);
impl Responder for Long {
    fn respond(&self, _: &str) -> Result<String, JarvisError> {
        Ok("x".repeat(20_000))
    }
    fn respond_in(&self, h: &[(String, String)], t: &str) -> Result<String, JarvisError> {
        *self.0.lock().unwrap() = h.to_vec();
        self.respond(t)
    }
}

#[test]
fn a_long_answer_is_shortened_not_refused_and_the_responder_sees_the_earlier_turns() {
    let dir = tmp("long");
    let core = start(&dir);
    let p = core.create_project("Talk").unwrap();
    let r = Arc::new(Long(Mutex::new(vec![])));
    core.set_responder(r.clone());
    let first = core.converse(&p, None, "one", false).unwrap();
    let reply = first["reply"].as_str().unwrap();
    assert!(
        reply.chars().count() <= 12_005 && reply.ends_with('…'),
        "shortened, not refused"
    );
    assert!(
        r.0.lock()
            .unwrap()
            .iter()
            .all(|(role, _)| role == "context"),
        "the first turn has no history (only the live-facts note)"
    );
    let conv = first["conversation"].as_str().unwrap().to_string();
    core.converse(&p, Some(&conv), "two", false).unwrap();
    let h: Vec<_> =
        r.0.lock()
            .unwrap()
            .iter()
            .filter(|(role, _)| role != "context")
            .cloned()
            .collect();
    assert_eq!(h.len(), 2, "{h:?}");
    assert_eq!((h[0].0.as_str(), h[0].1.as_str()), ("user", "one"));
    assert_eq!(h[1].0, "assistant");
    assert!(
        h[1].1.chars().count() <= 2_410,
        "each earlier turn is capped"
    );
    core.shutdown();
}

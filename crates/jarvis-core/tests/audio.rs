//! The audio session (REQ-VOICE-003): frame contract, bounded buffers, cancellation that wipes and
//! releases the microphone, raw audio discarded unless the owner opted in. Real core and database;
//! the microphone is a scripted stand-in, so nothing here records anything.

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_core::audio::{wipe, AudioFrame, AudioSession, MAX_SAMPLES};
use jarvis_core::capture::{CaptureSource, Poll};
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_ipc::Client;
use jarvis_privacy::at_rest::ObjectKeys;
use jarvis_privacy::keystore::MemoryKeyStore;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jaud-{}-{tag}", std::process::id()));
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

fn encrypted(core: &Core) {
    core.store().set_cipher(Arc::new(
        ObjectKeys::open(Arc::new(MemoryKeyStore::default())).unwrap(),
    ));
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

#[derive(Default)]
struct Counts {
    opens: AtomicUsize,
    closes: AtomicUsize,
}

enum Tail {
    End,
    Idle,
}

/// Delivers pre-encoded frames (good or hostile), then ends or goes quiet.
struct Script {
    c: Arc<Counts>,
    frames: VecDeque<Vec<u8>>,
    tail: Tail,
    fail_open: bool,
    pause: Duration,
    /// A quiet source that nobody ended gives up after 4 s, so a missing stop fails a test quickly
    /// instead of hanging it.
    born: Instant,
}

impl Script {
    fn new(c: &Arc<Counts>, frames: Vec<Vec<u8>>, tail: Tail) -> Box<Self> {
        Box::new(Script {
            c: c.clone(),
            frames: frames.into(),
            tail,
            fail_open: false,
            pause: Duration::ZERO,
            born: Instant::now(),
        })
    }
}

impl CaptureSource for Script {
    fn open(&mut self) -> Result<(), JarvisError> {
        if self.fail_open {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "no microphone",
            ));
        }
        self.c.opens.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn poll(&mut self, wait: Duration) -> Poll {
        if let Some(f) = self.frames.pop_front() {
            if !self.pause.is_zero() {
                std::thread::sleep(self.pause);
            }
            return Poll::Frame(f);
        }
        match self.tail {
            Tail::End => Poll::End,
            Tail::Idle if self.born.elapsed() > Duration::from_secs(4) => Poll::End,
            Tail::Idle => {
                std::thread::sleep(wait);
                Poll::Idle
            }
        }
    }
    fn close(&mut self) {
        self.c.closes.fetch_add(1, Ordering::SeqCst);
    }
}

fn frame(seq: u64, value: i16) -> AudioFrame {
    AudioFrame {
        seq,
        t_ms: seq * 10,
        rate: 16_000,
        samples: vec![value; 160],
    }
}

fn good(n: u64, value: i16) -> Vec<Vec<u8>> {
    (0..n).map(|i| frame(i, value).encode()).collect()
}

fn grant(core: &Core) {
    core.set_permission("microphone", "*", "grant", None)
        .unwrap();
}

fn active_captures(core: &Core) -> usize {
    core.capture_state().unwrap()["active"]
        .as_array()
        .unwrap()
        .len()
}

#[test]
fn the_frame_contract_is_strict_about_what_it_accepts() {
    let f = AudioFrame {
        seq: 7,
        t_ms: 70,
        rate: 16_000,
        samples: vec![-5, 0, 9, i16::MAX, i16::MIN],
    };
    assert_eq!(AudioFrame::decode(&f.encode()).unwrap(), f);
    assert_eq!(f.duration_ms(), 0);
    assert_eq!(frame(0, 1).duration_ms(), 10);
    let ok = frame(1, 3).encode();
    let mut cases: Vec<(&str, Vec<u8>)> = vec![("empty", vec![]), ("short", ok[..27].to_vec())];
    let mut m = ok.clone();
    m[0] = b'X';
    cases.push(("magic", m));
    let mut m = ok.clone();
    m.push(0);
    cases.push(("trailing byte", m));
    cases.push(("truncated samples", ok[..ok.len() - 1].to_vec()));
    let mut m = ok.clone();
    m[20..24].copy_from_slice(&12_345u32.to_le_bytes());
    cases.push(("odd rate", m));
    let mut m = ok.clone();
    m[24..28].copy_from_slice(&0u32.to_le_bytes());
    cases.push(("no samples", m));
    let mut m = ok.clone();
    m[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
    cases.push(("huge claimed length", m));
    let mut m = ok;
    m[24..28].copy_from_slice(&((MAX_SAMPLES + 1) as u32).to_le_bytes());
    cases.push(("one over the limit", m));
    let over = AudioFrame {
        seq: 0,
        t_ms: 0,
        rate: 48_000,
        samples: vec![1; MAX_SAMPLES + 1],
    };
    cases.push(("a consistent frame over the limit", over.encode()));
    let at = AudioFrame {
        seq: 0,
        t_ms: 0,
        rate: 48_000,
        samples: vec![1; MAX_SAMPLES],
    };
    assert!(
        AudioFrame::decode(&at.encode()).is_ok(),
        "the limit itself is allowed"
    );
    for (name, bytes) in cases {
        assert!(AudioFrame::decode(&bytes).is_err(), "{name}");
    }
    // Random and mutated input never panics.
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for _ in 0..3000 {
        let len = (next() % 400) as usize;
        let b: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let _ = AudioFrame::decode(&b);
        let mut v = frame(next() % 9, 5).encode();
        let i = (next() as usize) % v.len();
        v[i] ^= 1 << (next() % 8);
        let _ = AudioFrame::decode(&v);
    }
}

#[test]
fn a_session_delivers_frames_in_order_and_accounts_for_what_it_refused() {
    let core = start(&tmp("order").join("d"));
    grant(&core);
    let c = Arc::new(Counts::default());
    let mut frames = good(3, 11); // seq 0, 1, 2
    frames.push(frame(5, 11).encode()); // 3 and 4 never arrived
    frames.push(frame(5, 11).encode()); // repeated
    frames.push(frame(4, 11).encode()); // out of order
    let mut back = frame(6, 11);
    back.t_ms = 1; // time going backwards
    frames.push(back.encode());
    frames.push(vec![1, 2, 3]); // not a frame
    frames.push(frame(6, 11).encode());
    let s = AudioSession::start(&core, Script::new(&c, frames, Tail::End), 64, 10_000).unwrap();
    assert!(wait(5, || s.finished()));
    let st = s.stats();
    assert_eq!((st.frames_in, st.missing, st.rejected), (5, 2, 4), "{st:?}");
    let got = s.read(100);
    assert_eq!(
        got.iter().map(|f| f.seq).collect::<Vec<_>>(),
        vec![0, 1, 2, 5, 6]
    );
    assert!(got.windows(2).all(|w| w[0].t_ms <= w[1].t_ms));
    let r = s.wait().unwrap();
    assert_eq!((r.reason.as_str(), r.stats.frames_in), ("source ended", 5));
    assert_eq!(
        (
            c.opens.load(Ordering::SeqCst),
            c.closes.load(Ordering::SeqCst)
        ),
        (1, 1)
    );
    core.shutdown();
}

#[test]
fn test_voice_003_a_stalled_consumer_cannot_grow_memory() {
    let core = start(&tmp("bound").join("d"));
    grant(&core);
    let c = Arc::new(Counts::default());
    let s =
        AudioSession::start(&core, Script::new(&c, good(5000, 9), Tail::End), 32, 60_000).unwrap();
    assert!(wait(10, || s.finished()));
    assert!(s.buffered() <= 32, "{}", s.buffered());
    let st = s.stats();
    assert_eq!((st.frames_in, st.dropped_overflow), (5000, 5000 - 32));
    let kept = s.read(1000);
    assert_eq!(kept.len(), 32);
    assert_eq!(
        (kept[0].seq, kept[31].seq),
        (4968, 4999),
        "the newest audio is what is kept"
    );
    assert!(AudioSession::start(&core, Script::new(&c, vec![], Tail::End), 0, 1000).is_err());
    assert!(AudioSession::start(&core, Script::new(&c, vec![], Tail::End), 257, 1000).is_err());
    assert!(AudioSession::start(&core, Script::new(&c, vec![], Tail::End), 8, 0).is_err());
    assert!(
        AudioSession::start(&core, Script::new(&c, vec![], Tail::End), 8, 11 * 60_000).is_err()
    );
    core.shutdown();
}

#[test]
fn wiping_overwrites_every_sample_before_the_frames_go() {
    let mut q: VecDeque<AudioFrame> = (0..4).map(|i| frame(i, 100)).collect();
    assert_eq!(wipe(&mut q), 4 * 160);
    assert!(q.is_empty());
}

#[test]
fn test_voice_003_cancel_wipes_the_buffer_and_releases_the_microphone() {
    let core = start(&tmp("cancel").join("d"));
    grant(&core);
    let c = Arc::new(Counts::default());
    // Frames, then silence: the source is idle when the cancel comes.
    let s =
        AudioSession::start(&core, Script::new(&c, good(20, 4), Tail::Idle), 64, 60_000).unwrap();
    assert!(wait(5, || s.stats().frames_in == 20));
    assert_eq!((s.buffered(), active_captures(&core)), (20, 1));
    let t = Instant::now();
    let r = s.cancel().unwrap();
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "{:?}",
        t.elapsed()
    );
    assert_eq!(r.reason, "source ended");
    assert_eq!(
        (
            c.opens.load(Ordering::SeqCst),
            c.closes.load(Ordering::SeqCst)
        ),
        (1, 1),
        "the microphone is released"
    );
    assert_eq!(
        active_captures(&core),
        0,
        "and the capture is no longer shown as running"
    );
    let kinds: Vec<String> = core
        .store()
        .log_after(0, 1000)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(kinds.contains(&"capture.stopped".to_string()));
    core.shutdown();
}

#[test]
fn the_microphone_is_released_on_every_way_a_session_can_end() {
    let core = start(&tmp("release").join("d"));
    grant(&core);
    let c = Arc::new(Counts::default());
    let balanced = |c: &Counts| c.opens.load(Ordering::SeqCst) == c.closes.load(Ordering::SeqCst);
    // The owner revokes mid-session.
    let s =
        AudioSession::start(&core, Script::new(&c, good(5, 2), Tail::Idle), 16, 60_000).unwrap();
    assert!(wait(5, || s.stats().frames_in == 5));
    let t = Instant::now();
    assert_eq!(s.buffered(), 5);
    core.set_permission("microphone", "*", "revoke", None)
        .unwrap();
    assert!(wait(5, || s.finished()));
    assert_eq!(
        s.buffered(),
        0,
        "a withdrawn permission wipes what was buffered, before anyone reads it"
    );
    let r = s.wait().unwrap();
    assert_eq!(r.reason, "permission revoked");
    assert!(t.elapsed() < Duration::from_millis(500));
    assert!(balanced(&c) && c.opens.load(Ordering::SeqCst) == 1);
    // A new session is refused and opens nothing.
    assert_eq!(
        AudioSession::start(&core, Script::new(&c, vec![], Tail::End), 8, 1000)
            .err()
            .map(|e| e.code),
        Some(ErrorCode::PermissionDenied)
    );
    assert_eq!(c.opens.load(Ordering::SeqCst), 1);
    grant(&core);
    // The deadline ends a session that nobody ends.
    let t = Instant::now();
    let s = AudioSession::start(&core, Script::new(&c, vec![], Tail::Idle), 8, 300).unwrap();
    let r = s.wait().unwrap();
    assert_eq!(r.reason, "source ended");
    assert!(
        t.elapsed() >= Duration::from_millis(250) && t.elapsed() < Duration::from_secs(2),
        "{:?}",
        t.elapsed()
    );
    assert!(balanced(&c));
    // Dropping the handle is a cancel.
    let s = AudioSession::start(&core, Script::new(&c, good(3, 2), Tail::Idle), 8, 60_000).unwrap();
    assert!(wait(5, || s.stats().frames_in == 3));
    drop(s);
    assert!(balanced(&c));
    assert_eq!(active_captures(&core), 0);
    // A microphone that fails to open leaves nothing running.
    let mut bad = Script::new(&c, vec![], Tail::End);
    bad.fail_open = true;
    let s = AudioSession::start(&core, bad, 8, 1000).unwrap();
    assert!(s.wait().is_err());
    assert_eq!(active_captures(&core), 0);
    assert!(balanced(&c));
    core.shutdown();
}

fn files_contain(dir: &Path, needle: &[u8]) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(b) = std::fs::read(&p) {
                if b.windows(needle.len()).any(|w| w == needle) {
                    return true;
                }
            }
        }
    }
    false
}

/// 200 samples of a pattern that does not occur by accident.
fn pattern() -> Vec<u8> {
    [0x5A5B_i16, 0x1C1D, 0x2E2F, 0x3A3B]
        .iter()
        .flat_map(|s| s.to_le_bytes())
        .collect()
}

fn marked_frames(n: u64) -> Vec<Vec<u8>> {
    (0..n)
        .map(|i| {
            AudioFrame {
                seq: i,
                t_ms: i * 10,
                rate: 16_000,
                samples: [0x5A5B_i16, 0x1C1D, 0x2E2F, 0x3A3B]
                    .iter()
                    .cycle()
                    .take(160)
                    .copied()
                    .collect(),
            }
            .encode()
        })
        .collect()
}

#[test]
fn test_voice_003_raw_audio_is_not_stored_unless_the_owner_opted_in() {
    let dir = tmp("discard");
    let data = dir.join("d");
    let core = start(&data);
    grant(&core);
    assert!(!core.audio_keep_raw(), "off by default");
    let c = Arc::new(Counts::default());
    let s = AudioSession::start(
        &core,
        Script::new(&c, marked_frames(100), Tail::End),
        64,
        60_000,
    )
    .unwrap();
    let r = s.wait().unwrap();
    assert_eq!((r.stats.frames_in, r.recorded), (100, None));
    assert_eq!(
        core.audio_recordings().unwrap().as_array().unwrap().len(),
        0
    );
    core.shutdown();
    assert!(
        !files_contain(&dir, &pattern()),
        "raw audio is nowhere on disk"
    );
    // Turning it on needs encryption at rest.
    let core = start(&data);
    assert_eq!(
        core.set_audio_keep_raw(true).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
    assert!(!core.audio_keep_raw());
    core.shutdown();
}

#[test]
fn an_opted_in_recording_is_kept_encrypted_and_only_when_the_session_finishes() {
    let dir = tmp("optin");
    let data = dir.join("d");
    let core = start(&data);
    encrypted(&core);
    grant(&core);
    core.set_audio_keep_raw(true).unwrap();
    let c = Arc::new(Counts::default());
    // A cancelled session keeps nothing.
    let s = AudioSession::start(
        &core,
        Script::new(&c, marked_frames(30), Tail::Idle),
        64,
        60_000,
    )
    .unwrap();
    assert!(wait(5, || s.stats().frames_in == 30));
    let r = s.cancel().unwrap();
    assert_eq!(r.recorded, None);
    assert_eq!(
        core.audio_recordings().unwrap().as_array().unwrap().len(),
        0
    );
    // A finished one is stored.
    let s = AudioSession::start(
        &core,
        Script::new(&c, marked_frames(50), Tail::End),
        64,
        60_000,
    )
    .unwrap();
    let r = s.wait().unwrap();
    let id = r.recorded.expect("recorded");
    let rec = core.audio_recordings().unwrap();
    assert_eq!(
        (
            rec[0]["id"].as_str(),
            rec[0]["duration_ms"].as_i64(),
            rec[0]["rate"].as_i64()
        ),
        (Some(id.as_str()), Some(500), Some(16_000))
    );
    let ev: Vec<String> = core
        .store()
        .log_after(0, 1000)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert!(ev.contains(&"audio.recorded".to_string()));
    // It is encrypted in the database, and the owner can still export it.
    let out = core.export_to(&dir.join("out")).unwrap();
    let v: Value = serde_json::from_str(&std::fs::read_to_string(out).unwrap()).unwrap();
    let pcm = jarvis_core::workspace::b64_decode(
        v["audio_recordings"][0]["content_b64"].as_str().unwrap(),
    )
    .unwrap();
    assert_eq!(pcm.len(), 50 * 160 * 2);
    assert!(pcm.windows(8).any(|w| w == pattern().as_slice()));
    core.store().scrub().unwrap();
    assert!(!files_contain(&data, &pattern()), "encrypted at rest");
    // The setting survives a restart; deleting everything removes the recording and its content.
    core.shutdown();
    let core = start(&data);
    assert!(core.audio_keep_raw());
    let r = core
        .delete_my_data(jarvis_core::capture::DELETE_PHRASE)
        .unwrap();
    assert_eq!(r["objects"], 1);
    assert_eq!(
        core.audio_recordings().unwrap().as_array().unwrap().len(),
        0
    );
    core.set_audio_keep_raw(false).unwrap();
    core.shutdown();
}

#[test]
fn a_recording_stops_growing_at_sixty_seconds_and_retention_removes_it() {
    let dir = tmp("cap");
    let core = start(&dir.join("d"));
    encrypted(&core);
    grant(&core);
    core.set_audio_keep_raw(true).unwrap();
    let c = Arc::new(Counts::default());
    // 7000 frames of 10 ms is 70 s.
    let s =
        AudioSession::start(&core, Script::new(&c, good(7000, 3), Tail::End), 8, 60_000).unwrap();
    let r = s.wait().unwrap();
    assert_eq!(r.stats.frames_in, 7000);
    assert!(r.recorded.is_some());
    let ms = core.audio_recordings().unwrap()[0]["duration_ms"]
        .as_i64()
        .unwrap();
    assert!((59_000..=60_000).contains(&ms), "{ms}");
    // Retention.
    core.set_retention("audio_raw", Some(1)).unwrap();
    assert_eq!(
        core.apply_retention(jarvis_contracts::now_unix_ms())
            .unwrap()["audio_raw"],
        0
    );
    let later = jarvis_contracts::now_unix_ms() + 3 * 86_400_000;
    assert_eq!(core.apply_retention(later).unwrap()["audio_raw"], 1);
    assert_eq!(
        core.audio_recordings().unwrap().as_array().unwrap().len(),
        0
    );
    let objs: i64 = core
        .store()
        .read(|c| c.query_row("SELECT COUNT(*) FROM objects", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(objs, 0);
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
fn the_owner_sets_the_raw_audio_choice_over_ipc_and_the_shell_cannot() {
    let dir = tmp("ipc");
    let core = start(&dir.join("d"));
    let svc = core.serve_ipc(&dir.join("ipc"), "owner").unwrap();
    let mut cl = Client::connect(&dir.join("ipc"), "owner").unwrap();
    let (st, b) = call(&mut cl, "get.audio", "", &json!(""));
    assert_eq!(
        (
            st.as_str(),
            serde_json::from_str::<Value>(&b).unwrap()["keep_raw"].clone()
        ),
        ("OK", json!(false))
    );
    assert_eq!(
        call(&mut cl, "set.audio", "a1", &json!({"keep_raw": true})).0,
        "CAPABILITY_UNAVAILABLE"
    );
    assert_eq!(
        call(&mut cl, "set.audio", "a2", &json!({"keep_raw": "yes"})).0,
        "INVALID_ARGUMENT"
    );
    encrypted(&core);
    let (st, b) = call(&mut cl, "set.audio", "a3", &json!({"keep_raw": true}));
    assert_eq!(
        (
            st.as_str(),
            serde_json::from_str::<Value>(&b).unwrap()["keep_raw"].clone()
        ),
        ("OK", json!(true))
    );
    let main = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/src-tauri/src/main.rs"),
    )
    .unwrap();
    let line = main
        .lines()
        .find(|l| l.starts_with("const ALLOWED"))
        .unwrap();
    assert!(!line.contains("set.audio"));
    svc.stop("owner");
    core.shutdown();
}

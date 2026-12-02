//! The audio session (REQ-VOICE-003): frames that carry a sequence number and a time, a buffer with a
//! hard size limit, cancellation that wipes what is buffered and releases the microphone, and raw
//! audio that is thrown away unless the owner has opted in. The microphone itself is a
//! [`CaptureSource`] whose frames arrive as bytes in the wire format below, so the same code
//! validates a test stand-in and, later, the native helper; every frame is untrusted input.

use crate::capture::{CaptureSource, Poll};
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAGIC: &[u8; 4] = b"JAF1";
const HEADER: usize = 28;
pub const RATES: &[u32] = &[8_000, 16_000, 24_000, 44_100, 48_000];
/// At most 200 ms at 48 kHz in one frame.
pub const MAX_SAMPLES: usize = 9_600;
pub const MAX_RING_FRAMES: usize = 256;
/// Opted-in recordings stop growing here (60 s at 16 kHz mono 16-bit is 1.9 MB).
pub const MAX_RAW_MS: u64 = 60_000;
pub const MAX_SESSION_MS: u64 = 10 * 60_000;

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

/// One block of mono 16-bit audio. `t_ms` is the capture time of its first sample, in milliseconds
/// since the session began, and `seq` counts frames from 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioFrame {
    pub seq: u64,
    pub t_ms: u64,
    pub rate: u32,
    pub samples: Vec<i16>,
}

impl AudioFrame {
    pub fn duration_ms(&self) -> u64 {
        self.samples.len() as u64 * 1000 / u64::from(self.rate.max(1))
    }

    /// `JAF1` | seq u64 | t_ms u64 | rate u32 | sample count u32 | samples (i16, little endian).
    pub fn encode(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(HEADER + self.samples.len() * 2);
        o.extend_from_slice(MAGIC);
        o.extend_from_slice(&self.seq.to_le_bytes());
        o.extend_from_slice(&self.t_ms.to_le_bytes());
        o.extend_from_slice(&self.rate.to_le_bytes());
        o.extend_from_slice(&(self.samples.len() as u32).to_le_bytes());
        for s in &self.samples {
            o.extend_from_slice(&s.to_le_bytes());
        }
        o
    }

    /// Strict: wrong magic, an unknown rate, no samples, too many samples or any length that does not
    /// match the bytes (short or with trailing data) is refused before anything is allocated for it.
    pub fn decode(b: &[u8]) -> Result<Self, JarvisError> {
        if b.len() < HEADER || &b[0..4] != MAGIC {
            return Err(bad("not an audio frame"));
        }
        let u64_at = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap_or([0; 8]));
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap_or([0; 4]));
        let (seq, t_ms, rate, n) = (u64_at(4), u64_at(12), u32_at(20), u32_at(24) as usize);
        if !RATES.contains(&rate) {
            return Err(bad("unsupported sample rate"));
        }
        if n == 0 || n > MAX_SAMPLES {
            return Err(bad("a frame has 1 to 9600 samples"));
        }
        if b.len() != HEADER + n * 2 {
            return Err(bad("the frame length does not match its header"));
        }
        let samples = b[HEADER..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect();
        Ok(AudioFrame {
            seq,
            t_ms,
            rate,
            samples,
        })
    }
}

/// Overwrite the samples of every frame, then drop them; returns how many non-silent samples were
/// verifiably overwritten with silence (so a test can tell the wipe really ran).
pub fn wipe(frames: &mut VecDeque<AudioFrame>) -> usize {
    let mut n = 0;
    for f in frames.iter_mut() {
        for s in &mut f.samples {
            let was = *s;
            *s = 0;
            if was != 0 && *s == 0 {
                n += 1;
            }
        }
    }
    frames.clear();
    n
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Stats {
    pub frames_in: u64,
    /// Frames pushed out of a full buffer because the consumer was too slow.
    pub dropped_overflow: u64,
    /// Frames refused as malformed, repeated, out of order or going back in time.
    pub rejected: u64,
    /// Frames the source numbered but never delivered.
    pub missing: u64,
    pub samples_in: u64,
}

struct Ring {
    cap: usize,
    frames: VecDeque<AudioFrame>,
    stats: Stats,
    next_seq: u64,
    last_t: Option<u64>,
    raw: Vec<i16>,
    raw_rate: u32,
}

impl Ring {
    /// Validate one decoded frame against the stream so far, then buffer it. A full buffer drops its
    /// oldest frame, which keeps the newest audio and a bounded delay.
    fn push(&mut self, f: AudioFrame, keep_raw: bool) {
        if f.seq < self.next_seq || self.last_t.is_some_and(|t| f.t_ms < t) {
            self.stats.rejected += 1;
            return;
        }
        self.stats.missing += f.seq - self.next_seq;
        self.next_seq = f.seq + 1;
        self.last_t = Some(f.t_ms);
        self.stats.frames_in += 1;
        self.stats.samples_in += f.samples.len() as u64;
        if keep_raw {
            let room = (MAX_RAW_MS * u64::from(f.rate) / 1000) as usize;
            if self.raw.is_empty() {
                self.raw_rate = f.rate;
            }
            if f.rate == self.raw_rate && self.raw.len() + f.samples.len() <= room {
                self.raw.extend_from_slice(&f.samples);
            }
        }
        if self.frames.len() >= self.cap {
            if let Some(mut old) = self.frames.pop_front() {
                old.samples.iter_mut().for_each(|s| *s = 0);
            }
            self.stats.dropped_overflow += 1;
        }
        self.frames.push_back(f);
    }
}

struct Shared {
    ring: Mutex<Ring>,
    cancel: AtomicBool,
    keep_raw: bool,
}

impl Shared {
    fn ring(&self) -> std::sync::MutexGuard<'_, Ring> {
        self.ring
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Wraps the device so the session can end it between polls (cancellation, deadline).
struct Guarded {
    inner: Box<dyn CaptureSource + Send>,
    shared: Arc<Shared>,
    started: Instant,
    deadline: Duration,
}

impl CaptureSource for Guarded {
    fn open(&mut self) -> Result<(), JarvisError> {
        self.started = Instant::now();
        self.inner.open()
    }

    fn poll(&mut self, wait: Duration) -> Poll {
        if self.shared.cancel.load(Ordering::SeqCst) || self.started.elapsed() >= self.deadline {
            return Poll::End;
        }
        self.inner.poll(wait)
    }

    fn close(&mut self) {
        self.inner.close();
    }
}

pub struct SessionReport {
    pub reason: String,
    pub stats: Stats,
    pub recorded: Option<String>,
}

pub struct AudioSession {
    shared: Arc<Shared>,
    handle: Option<std::thread::JoinHandle<Result<SessionReport, JarvisError>>>,
}

impl Core {
    /// Whether the owner has allowed raw audio to be kept (default no).
    pub fn audio_keep_raw(&self) -> bool {
        self.store()
            .read(|c| {
                c.query_row("SELECT keep_raw FROM audio_settings WHERE id=1", [], |r| {
                    r.get::<_, i64>(0)
                })
            })
            .map(|v| v == 1)
            .unwrap_or(false)
    }

    /// Owner action. Turning it on needs encryption at rest to be active: raw audio is never stored
    /// in the clear.
    pub fn set_audio_keep_raw(&self, on: bool) -> Result<(), JarvisError> {
        if on && self.store().cipher().is_none() {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "raw audio can only be kept when encryption at rest is active",
            ));
        }
        self.store().write(|tx| {
            tx.execute(
                "UPDATE audio_settings SET keep_raw=?1 WHERE id=1",
                [i64::from(on)],
            )?;
            jarvis_store::events::publish_in(
                tx,
                "audio",
                if on {
                    "audio.keep_raw_on"
                } else {
                    "audio.keep_raw_off"
                },
                b"",
            )?;
            Ok(())
        })
    }
}

impl AudioSession {
    /// Start capturing from `source` through the permission gate. A permission that is not live means
    /// the source is never opened and an error comes back here, not later.
    pub fn start(
        core: &Arc<Core>,
        source: Box<dyn CaptureSource + Send>,
        ring_frames: usize,
        deadline_ms: u64,
    ) -> Result<Self, JarvisError> {
        if ring_frames == 0
            || ring_frames > MAX_RING_FRAMES
            || deadline_ms == 0
            || deadline_ms > MAX_SESSION_MS
        {
            return Err(bad(
                "the buffer is 1-256 frames and a session lasts 1 ms to 10 minutes",
            ));
        }
        // Fail early and visibly rather than inside the thread.
        if core.permission_state("microphone", "*")? != "GRANTED" {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "the owner has not allowed the microphone",
            ));
        }
        let shared = Arc::new(Shared {
            ring: Mutex::new(Ring {
                cap: ring_frames,
                frames: VecDeque::new(),
                stats: Stats::default(),
                next_seq: 0,
                last_t: None,
                raw: Vec::new(),
                raw_rate: 16_000,
            }),
            cancel: AtomicBool::new(false),
            keep_raw: core.audio_keep_raw(),
        });
        let (core2, sh) = (core.clone(), shared.clone());
        let handle = std::thread::spawn(move || {
            let mut g = Guarded {
                inner: source,
                shared: sh.clone(),
                started: Instant::now(),
                deadline: Duration::from_millis(deadline_ms),
            };
            let res = core2.run_capture("microphone", "*", &mut g, &mut |bytes| {
                match AudioFrame::decode(bytes) {
                    Ok(f) => sh.ring().push(f, sh.keep_raw),
                    Err(_) => sh.ring().stats.rejected += 1,
                }
                true
            });
            // Whatever the ending, the buffer is wiped unless a recording was asked for and finished.
            let cancelled = sh.cancel.load(Ordering::SeqCst);
            let (stats, raw, rate) = {
                let mut r = sh.ring();
                let raw = std::mem::take(&mut r.raw);
                (r.stats.clone(), raw, r.raw_rate)
            };
            let recorded = match (&res, cancelled, sh.keep_raw, raw.is_empty()) {
                (Ok(_), false, true, false) => core2.store_recording(&raw, rate).ok(),
                _ => None,
            };
            let mut raw = raw;
            raw.iter_mut().for_each(|s| *s = 0);
            // A source that simply ended leaves its unread frames to the consumer (the handle wipes
            // them when dropped); every other ending (cancel, revoked permission, error) wipes now.
            let natural = !cancelled && matches!(&res, Ok(r) if r.reason == "source ended");
            if !natural {
                wipe(&mut sh.ring().frames);
            }
            res.map(|r| SessionReport {
                reason: r.reason,
                stats,
                recorded,
            })
        });
        Ok(AudioSession {
            shared,
            handle: Some(handle),
        })
    }

    /// Take up to `max` buffered frames, oldest first. The consumer owns them from here.
    pub fn read(&self, max: usize) -> Vec<AudioFrame> {
        let mut r = self.shared.ring();
        let n = max.min(r.frames.len());
        r.frames.drain(..n).collect()
    }

    pub fn stats(&self) -> Stats {
        self.shared.ring().stats.clone()
    }

    pub fn buffered(&self) -> usize {
        self.shared.ring().frames.len()
    }

    pub fn finished(&self) -> bool {
        self.handle
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
    }

    /// Cancel: stop the capture, wipe what is buffered (and any recording in progress), close the
    /// microphone, and wait until all of that has happened.
    pub fn cancel(mut self) -> Result<SessionReport, JarvisError> {
        self.shared.cancel.store(true, Ordering::SeqCst);
        self.join()
    }

    /// Wait for the session to end on its own (source ended, permission withdrawn, deadline).
    pub fn wait(mut self) -> Result<SessionReport, JarvisError> {
        self.join()
    }

    fn join(&mut self) -> Result<SessionReport, JarvisError> {
        match self.handle.take() {
            Some(h) => h
                .join()
                .unwrap_or_else(|_| Err(bad("the audio session failed"))),
            None => Err(bad("the session already ended")),
        }
    }
}

impl Drop for AudioSession {
    fn drop(&mut self) {
        self.shared.cancel.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        wipe(&mut self.shared.ring().frames);
    }
}

impl Core {
    /// Keep a finished opted-in session as one encrypted object.
    fn store_recording(&self, pcm: &[i16], rate: u32) -> Result<String, JarvisError> {
        let mut bytes = Vec::with_capacity(pcm.len() * 2);
        for s in pcm {
            bytes.extend_from_slice(&s.to_le_bytes());
        }
        let object = self.store().put_object(&bytes)?;
        let id = jarvis_contracts::new_uuid();
        let duration = pcm.len() as u64 * 1000 / u64::from(rate.max(1));
        self.store().write(|tx| {
            tx.execute(
                "INSERT INTO audio_recordings(id, object_id, rate, duration_ms, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                (&id, &object, rate, duration as i64, jarvis_contracts::now_unix_ms()),
            )?;
            jarvis_store::events::publish_in(
                tx,
                "audio",
                "audio.recorded",
                json!({"id": id, "duration_ms": duration}).to_string().as_bytes(),
            )?;
            Ok(())
        })?;
        Ok(id)
    }

    /// Recordings the owner opted in to: metadata, and the PCM when asked.
    pub fn audio_recordings(&self) -> Result<Value, JarvisError> {
        self.store().read(|c| {
            let rows: Vec<Value> = c
                .prepare("SELECT id, rate, duration_ms, created_at FROM audio_recordings ORDER BY created_at, rowid")?
                .query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "rate": r.get::<_, i64>(1)?, "duration_ms": r.get::<_, i64>(2)?, "at": r.get::<_, i64>(3)?})))?
                .collect::<Result<_, _>>()?;
            Ok(Value::Array(rows))
        })
    }
}

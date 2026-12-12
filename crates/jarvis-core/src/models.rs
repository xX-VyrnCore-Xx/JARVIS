//! Voice models the owner can download from the Control Center: Piper speech output and the Whisper.cpp
//! speech-recognition model. Each file is pinned by size and SHA-256; a mismatch is deleted. Downloading
//! starts only after the owner approves it; the downloader sends no user audio or transcript.

use crate::speech::{Synth, Utterance, VoiceParams};
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

pub struct FileSpec {
    pub name: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
}

pub struct Entry {
    pub id: &'static str,
    /// `voice` (a Piper voice) or `engine` (the program that makes the voice).
    pub kind: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    pub files: &'static [FileSpec],
}

macro_rules! concat_hf {
    ($p:literal) => {
        concat!(
            "https://huggingface.co/rhasspy/piper-voices/resolve/main/",
            $p
        )
    };
}

pub const CATALOG: &[Entry] = &[
    Entry {
        id: "piper-engine",
        kind: "engine",
        title: "Piper voice engine (macOS, Apple silicon)",
        note: "The program that turns text into speech on this Mac. From the Piper project (MIT); it contains the espeak-ng data (GPL-3). Needed for the voices below.",
        files: &[FileSpec {
            name: "piper_macos_aarch64.tar.gz",
            url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_macos_aarch64.tar.gz",
            sha256: "6b1eb03b3735946cb35216e063e7eebcc33a6bbf5dd96ec0217959bf1cdcb0cc",
            bytes: 19_146_957,
        }],
    },
    Entry {
        id: "voice-it-paola",
        kind: "voice",
        title: "Italian voice: Paola (medium quality)",
        note: "A natural Italian voice that runs on this Mac only. About 63 MB.",
        files: &[
            FileSpec {
                name: "voice.onnx",
                url: concat_hf!("it/it_IT/paola/medium/it_IT-paola-medium.onnx"),
                sha256: "f9b8658aa8c01f8280aa88488f6e7643a639b6225a81514c40440a01f6364a20",
                bytes: 63_221_984,
            },
            FileSpec {
                name: "voice.onnx.json",
                url: concat_hf!("it/it_IT/paola/medium/it_IT-paola-medium.onnx.json"),
                sha256: "10e46e8534dd2d4051f1534ba6542f189f854454acea44a6d45ff464a83260fa",
                bytes: 6_114,
            },
        ],
    },
    Entry {
        id: "voice-en-alan",
        kind: "voice",
        title: "English voice: Alan, British (medium quality)",
        note: "A natural British English voice that runs on this Mac only. About 63 MB.",
        files: &[
            FileSpec {
                name: "voice.onnx",
                url: concat_hf!("en/en_GB/alan/medium/en_GB-alan-medium.onnx"),
                sha256: "149984ff0aedb53d9d5a0051f5ce5d0532bca5237d7a8f16ec624d4d98904dd1",
                bytes: 63_221_984,
            },
            FileSpec {
                name: "voice.onnx.json",
                url: concat_hf!("en/en_GB/alan/medium/en_GB-alan-medium.onnx.json"),
                sha256: "7031e69a78c5341023de991664157704abc5c2e1e8068cdf0e91c7338fcfe685",
                bytes: 6_251,
            },
        ],
    },
];

/// Hosts a pinned file may be fetched from, including where the hosts redirect to. The SHA-256 pin, not
/// the host, decides whether the file is accepted.
pub fn host_allowed(h: &str) -> bool {
    matches!(
        h,
        "huggingface.co"
            | "github.com"
            | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
    ) || h.ends_with(".hf.co")
}

/// Fetches one file to a path; a test replaces it with a fixture.
pub trait Fetch: Send + Sync {
    fn get(&self, url: &str, dest: &Path, max: u64, progress: &dyn Fn(u64)) -> Result<u64, String>;
}

pub struct HttpsFetch;
impl Fetch for HttpsFetch {
    fn get(&self, url: &str, dest: &Path, max: u64, progress: &dyn Fn(u64)) -> Result<u64, String> {
        use jarvis_gateway::https::{download, DownloadError as E};
        download(url, dest, max, &host_allowed, progress).map_err(|e| {
            match e {
                E::Refused => "the address is not an allowed https host",
                E::Connect => "could not download: check the internet connection",
                E::Status(_) => "the download server refused the request",
                E::TooLarge => "the file is larger than expected",
                E::Write => "the file could not be written to the disk",
            }
            .to_string()
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum State {
    Downloading { done: u64, total: u64 },
    Failed(String),
}

pub struct Models {
    dir: PathBuf,
    fetch: Arc<dyn Fetch>,
    state: Mutex<HashMap<String, State>>,
}

fn unavailable(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::CapabilityUnavailable, m)
}

pub fn entry(id: &str) -> Option<&'static Entry> {
    CATALOG.iter().find(|e| e.id == id)
}

fn sha256_file(p: &Path) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let (mut h, mut buf) = (Sha256::new(), vec![0u8; 64 * 1024]);
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

impl Models {
    pub fn new(dir: &Path, fetch: Arc<dyn Fetch>) -> Arc<Self> {
        Arc::new(Models {
            dir: dir.to_path_buf(),
            fetch,
            state: Mutex::new(HashMap::new()),
        })
    }

    fn st(&self) -> std::sync::MutexGuard<'_, HashMap<String, State>> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn at(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    pub fn installed(&self, e: &Entry) -> bool {
        if e.kind == "engine" {
            return self.at(e.id).join("piper/piper").is_file();
        }
        e.files.iter().all(|f| {
            std::fs::metadata(self.at(e.id).join(f.name)).is_ok_and(|m| m.len() == f.bytes)
        })
    }

    pub fn view(&self) -> Value {
        let st = self.st().clone();
        let items: Vec<Value> = CATALOG
            .iter()
            .map(|e| {
                let total: u64 = e.files.iter().map(|f| f.bytes).sum();
                let (state, percent, error, got) = if self.installed(e) {
                    ("installed", 100, String::new(), total)
                } else {
                    match st.get(e.id) {
                        Some(State::Downloading { done, total }) => (
                            "downloading",
                            if *total == 0 { 0 } else { done * 100 / total },
                            String::new(),
                            (*done).min(*total),
                        ),
                        Some(State::Failed(m)) => ("failed", 0, m.clone(), 0),
                        None => ("absent", 0, String::new(), 0),
                    }
                };
                json!({"id": e.id, "kind": e.kind, "title": e.title, "note": e.note,
                       "bytes": total, "done": got, "state": state, "percent": percent, "error": error})
            })
            .collect();
        let ready = CATALOG
            .iter()
            .any(|e| e.kind == "voice" && self.installed(e))
            && self.piper().is_some();
        // No speech recogniser is shipped on Windows yet (planned), so it is never ready.
        let recognition_ready = false;
        json!({"models": items, "voice_ready": ready, "recognition_ready": recognition_ready})
    }

    /// Start the download of one entry in the background. The owner has approved it already.
    pub fn install(self: &Arc<Self>, id: &str) -> Result<(), JarvisError> {
        let e = entry(id).ok_or_else(|| unavailable("unknown voice model"))?;
        {
            let mut st = self.st();
            if matches!(st.get(id), Some(State::Downloading { .. })) {
                return Ok(());
            }
            st.insert(
                id.to_string(),
                State::Downloading {
                    done: 0,
                    total: e.files.iter().map(|f| f.bytes).sum(),
                },
            );
        }
        let me = self.clone();
        std::thread::spawn(move || {
            let r = me.run_install(e);
            let mut st = me.st();
            match r {
                Ok(()) => {
                    st.remove(e.id);
                }
                Err(m) => {
                    st.insert(e.id.to_string(), State::Failed(m));
                }
            }
        });
        Ok(())
    }

    /// The whole install, in the calling thread (tests use it directly).
    pub fn run_install(&self, e: &Entry) -> Result<(), String> {
        let dir = self.at(e.id);
        std::fs::create_dir_all(&dir).map_err(|_| "the folder could not be created".to_string())?;
        let total: u64 = e.files.iter().map(|f| f.bytes).sum();
        let mut before = 0u64;
        for f in e.files {
            let part = dir.join(format!("{}.part", f.name));
            let base = before;
            let got = self
                .fetch
                .get(f.url, &part, f.bytes, &|n| {
                    if let Some(State::Downloading { done, .. }) = self.st().get_mut(e.id) {
                        *done = base + n;
                    }
                })
                .inspect_err(|_| {
                    let _ = std::fs::remove_file(&part);
                })?;
            if got != f.bytes || sha256_file(&part).as_deref() != Some(f.sha256) {
                let _ = std::fs::remove_file(&part);
                return Err(
                    "the downloaded file does not match the expected one and was deleted".into(),
                );
            }
            let dest = dir.join(f.name);
            std::fs::rename(&part, &dest).map_err(|_| "the file could not be saved".to_string())?;
            before += f.bytes;
            if let Some(State::Downloading { done, .. }) = self.st().get_mut(e.id) {
                *done = before.min(total);
            }
        }
        if e.kind == "engine" {
            let archive = dir.join(e.files[0].name);
            let r = unpack(&archive, &dir);
            let _ = std::fs::remove_file(&archive);
            r?;
        }
        Ok(())
    }

    pub fn remove(&self, id: &str) -> Result<(), JarvisError> {
        entry(id).ok_or_else(|| unavailable("unknown voice model"))?;
        self.st().remove(id);
        let _ = std::fs::remove_dir_all(self.at(id));
        Ok(())
    }

    /// The Piper program and the first installed voice, when both are installed.
    pub fn piper(&self) -> Option<(PathBuf, PathBuf)> {
        let engine = CATALOG.iter().find(|e| e.kind == "engine")?;
        let exe = self.at(engine.id).join("piper/piper");
        if !exe.is_file() {
            return None;
        }
        let voice = CATALOG
            .iter()
            .filter(|e| e.kind == "voice" && self.installed(e))
            .map(|e| self.at(e.id).join("voice.onnx"))
            .next()?;
        Some((exe, voice))
    }

    /// Bytes held by pieces of downloads that did not finish (`.part` files and the scratch folder).
    pub fn leftovers_bytes(&self) -> u64 {
        let mut total = crate::storage::dir_size(&self.scratch());
        for e in CATALOG {
            if let Ok(rd) = std::fs::read_dir(self.at(e.id)) {
                for f in rd.flatten() {
                    if f.file_name().to_string_lossy().ends_with(".part") {
                        total += f
                            .metadata()
                            .map_or(0, |m| if m.is_file() { m.len() } else { 0 });
                    }
                }
            }
        }
        total
    }

    /// Delete those pieces. `None` while a download is running (it would pull the file from under it).
    pub fn clear_leftovers(&self) -> Option<u64> {
        if self
            .st()
            .values()
            .any(|s| matches!(s, State::Downloading { .. }))
        {
            return None;
        }
        let before = self.leftovers_bytes();
        crate::storage::clear_dir(&self.scratch());
        for e in CATALOG {
            if let Ok(rd) = std::fs::read_dir(self.at(e.id)) {
                for f in rd.flatten() {
                    if f.file_name().to_string_lossy().ends_with(".part") {
                        let _ = std::fs::remove_file(f.path());
                    }
                }
            }
        }
        Some(before.saturating_sub(self.leftovers_bytes()))
    }

    fn scratch(&self) -> PathBuf {
        self.dir.join(".tmp")
    }
}

/// Unpack the engine archive with the system `tar`, after checking that no entry leaves the folder.
fn unpack(archive: &Path, into: &Path) -> Result<(), String> {
    let list = Command::new("/usr/bin/tar")
        .arg("-tzf")
        .arg(archive)
        .output()
        .map_err(|_| "the archive could not be opened".to_string())?;
    let text = String::from_utf8_lossy(&list.stdout);
    if !list.status.success()
        || text.lines().any(|l| {
            l.starts_with('/') || l.split('/').any(|p| p == "..") || !l.starts_with("piper")
        })
    {
        return Err("the archive holds files outside its folder and was refused".into());
    }
    let ok = Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .status()
        .is_ok_and(|s| s.success());
    if ok && into.join("piper/piper").is_file() {
        Ok(())
    } else {
        Err("the archive could not be unpacked".into())
    }
}

// ---- speaking with an installed voice ----

/// Plays one sentence: Piper writes a sound file, then `afplay` plays it. One value, two steps, so the
/// speaker can interrupt it at any point.
struct PiperUtterance {
    synth: Option<Child>,
    play: Option<Child>,
    wav: PathBuf,
}

impl Utterance for PiperUtterance {
    fn is_playing(&mut self) -> bool {
        if let Some(c) = self.synth.as_mut() {
            match c.try_wait() {
                Ok(None) => return true,
                Ok(Some(s)) if s.success() => {
                    self.synth = None;
                    self.play = Command::new("/usr/bin/afplay")
                        .arg(&self.wav)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .ok();
                }
                _ => {
                    self.synth = None;
                    return false;
                }
            }
        }
        match self.play.as_mut() {
            Some(p) => matches!(p.try_wait(), Ok(None)),
            None => false,
        }
    }
    fn stop(&mut self) {
        for c in [self.synth.take(), self.play.take()].into_iter().flatten() {
            let mut c = c;
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for PiperUtterance {
    fn drop(&mut self) {
        self.stop();
        let _ = std::fs::remove_file(&self.wav);
    }
}

/// Speaks with an installed Piper voice, and with the macOS voice when none is installed or it cannot start.
pub struct AutoVoice {
    pub models: Arc<Models>,
    pub fallback: Arc<dyn Synth>,
}

impl Synth for AutoVoice {
    fn name(&self) -> &str {
        "auto"
    }

    fn start(&self, text: &str, p: &VoiceParams) -> Result<Box<dyn Utterance>, JarvisError> {
        p.validate()?;
        crate::speech::check_text(text)?;
        if let Some((exe, voice)) = self.models.piper() {
            if let Some(u) = self.models.start_piper(&exe, &voice, text, p) {
                return Ok(u);
            }
        }
        self.fallback.start(text, p)
    }
}

impl Models {
    fn start_piper(
        &self,
        exe: &Path,
        voice: &Path,
        text: &str,
        p: &VoiceParams,
    ) -> Option<Box<dyn Utterance>> {
        let tmp = self.scratch();
        std::fs::create_dir_all(&tmp).ok()?;
        let wav = tmp.join(format!("{}.wav", jarvis_contracts::new_uuid()));
        // Speed: 175 words a minute is the normal pace (length scale 1.0); a higher rate is a smaller scale.
        let scale = (175.0 / f64::from(p.rate_wpm)).clamp(0.5, 1.6);
        let mut child = Command::new(exe)
            .arg("--model")
            .arg(voice)
            .arg("--output_file")
            .arg(&wav)
            .arg("--length_scale")
            .arg(format!("{scale:.2}"))
            .current_dir(exe.parent()?)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        {
            use std::io::Write;
            let mut stdin = child.stdin.take()?;
            // One line: Piper speaks each line as a sentence.
            let line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
            stdin.write_all(line.as_bytes()).ok()?;
            stdin.write_all(b"\n").ok()?;
        }
        Some(Box::new(PiperUtterance {
            synth: Some(child),
            play: None,
            wav,
        }))
    }
}

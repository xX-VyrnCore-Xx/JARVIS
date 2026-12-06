//! Voice models (ADR-028, ADR-032): pinned files, a download only after approval, a mismatch is deleted,
//! and an installed voice is used by itself. The network is a fixture; nothing is downloaded.

use jarvis_core::approvals::Decided;
use jarvis_core::models::{host_allowed, AutoVoice, Entry, Fetch, FileSpec, Models, CATALOG};
use jarvis_core::policy::Gate;
use jarvis_core::speech::{Synth, SystemSay, Utterance, VoiceParams};
use jarvis_core::{Core, CoreConfig};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jmo-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

#[derive(Default)]
struct Fixture {
    body: Vec<u8>,
    fail: bool,
    urls: Mutex<Vec<String>>,
}
impl Fetch for Fixture {
    fn get(
        &self,
        url: &str,
        dest: &Path,
        _max: u64,
        progress: &dyn Fn(u64),
    ) -> Result<u64, String> {
        self.urls.lock().unwrap().push(url.into());
        if self.fail {
            return Err("could not download: check the internet connection".into());
        }
        std::fs::write(dest, &self.body).unwrap();
        progress(self.body.len() as u64);
        Ok(self.body.len() as u64)
    }
}

fn entry_for(body: &[u8], claimed: &[u8]) -> &'static Entry {
    let files: &'static [FileSpec] = Box::leak(Box::new([FileSpec {
        name: "voice.onnx",
        url: "https://huggingface.co/x/voice.onnx",
        sha256: Box::leak(hex(claimed).into_boxed_str()),
        bytes: body.len() as u64,
    }]));
    Box::leak(Box::new(Entry {
        id: "voice-test",
        kind: "voice",
        title: "Test",
        note: "",
        files,
    }))
}

#[test]
fn the_catalogue_pins_every_file_on_an_allowed_https_host() {
    assert!(CATALOG.len() >= 3);
    for e in CATALOG {
        assert!(!e.files.is_empty());
        for f in e.files {
            let host = f
                .url
                .strip_prefix("https://")
                .unwrap()
                .split('/')
                .next()
                .unwrap();
            assert!(host_allowed(host), "{}", f.url);
            assert_eq!(f.sha256.len(), 64, "{}", f.name);
            assert!(f.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(f.bytes > 0);
        }
    }
    assert!(host_allowed("us.aws.cdn.hf.co"));
    assert!(!host_allowed("evil.example"));
    assert!(!host_allowed("hf.co.evil.example"));
    assert!(!host_allowed("huggingface.co.evil.example"));
    #[cfg(target_os = "macos")]
    {
        let whisper = CATALOG
            .iter()
            .find(|e| e.id == "whisper-tiny-q5_1")
            .expect("the offline recognizer model is catalogued");
        assert_eq!(whisper.kind, "recognizer");
        assert_eq!(whisper.files[0].bytes, 32_152_673);
        assert_eq!(
            whisper.files[0].sha256,
            "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7"
        );
        assert!(whisper.files[0]
            .url
            .starts_with("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/"));
    }
}

#[test]
fn a_file_that_matches_its_pin_is_installed_and_one_that_does_not_is_deleted() {
    let dir = tmp("pin");
    let good = b"weights".to_vec();
    let net = Arc::new(Fixture {
        body: good.clone(),
        ..Fixture::default()
    });
    let m = Models::new(&dir, net.clone());
    let e = entry_for(&good, &good);
    assert!(!m.installed(e));
    m.run_install(e).unwrap();
    assert!(m.installed(e));
    assert_eq!(
        std::fs::read(dir.join("voice-test/voice.onnx")).unwrap(),
        good
    );
    assert!(!dir.join("voice-test/voice.onnx.part").exists());

    let dir = tmp("pin-bad");
    let net = Arc::new(Fixture {
        body: b"tampered".to_vec(),
        ..Fixture::default()
    });
    let m = Models::new(&dir, net);
    let e = entry_for(b"tampered", b"something else");
    let err = m.run_install(e).unwrap_err();
    assert!(err.contains("does not match"), "{err}");
    assert!(!m.installed(e));
    assert!(!dir.join("voice-test/voice.onnx").exists());
    assert!(
        !dir.join("voice-test/voice.onnx.part").exists(),
        "nothing unverified is left"
    );
}

#[test]
fn a_download_starts_only_after_the_owner_approves_and_a_failure_is_shown_in_words() {
    let mut c = CoreConfig::new(&tmp("core"), Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    let core = Core::start(c, Gate::default()).unwrap();
    let net = Arc::new(Fixture {
        fail: true,
        ..Fixture::default()
    });
    core.attach_models(Models::new(&tmp("models"), net.clone()));
    let id = "voice-it-paola";
    // Asking changes nothing and fetches nothing.
    let a = core.models_request(id).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(net.urls.lock().unwrap().is_empty());
    let pending = core.pending_approvals().unwrap();
    assert_eq!(pending[0].tool, "core.models.install");
    assert!(
        pending[0].summary.contains("SHA-256")
            && pending[0]
                .summary
                .contains("no audio, transcript or personal content")
    );
    assert_eq!(core.decide_approval(&a, false).unwrap(), Decided::Denied);
    assert!(
        net.urls.lock().unwrap().is_empty(),
        "denied: nothing fetched"
    );
    // Approved: the download starts (here it fails, as the fixture says) and the window can read why.
    let a = core.models_request(id).unwrap()["approval"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(matches!(
        core.decide_approval(&a, true).unwrap(),
        Decided::Executed { .. }
    ));
    let mut shown = String::new();
    for _ in 0..100 {
        let v = core.models_view();
        let m = v["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .unwrap()
            .clone();
        if m["state"] == "failed" {
            shown = m["error"].as_str().unwrap().to_string();
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(shown.contains("internet connection"), "{shown}");
    assert!(net.urls.lock().unwrap()[0].starts_with("https://huggingface.co/"));
    assert!(core.models_request("no-such-model").is_err());
    core.shutdown();
}

struct Counting(AtomicUsize);
impl Synth for Counting {
    fn name(&self) -> &str {
        "counting"
    }
    fn start(
        &self,
        _t: &str,
        _p: &VoiceParams,
    ) -> Result<Box<dyn Utterance>, jarvis_contracts::JarvisError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(jarvis_contracts::JarvisError::new(
            jarvis_contracts::ErrorCode::CapabilityUnavailable,
            "stand-in",
        ))
    }
}

#[test]
fn with_no_voice_installed_the_macos_voice_speaks() {
    let m = Models::new(&tmp("auto"), Arc::new(Fixture::default()));
    assert!(m.piper().is_none());
    let fallback = Arc::new(Counting(AtomicUsize::new(0)));
    let auto = AutoVoice {
        models: m,
        fallback: fallback.clone(),
    };
    let _ = auto.start("hello", &VoiceParams::default());
    assert_eq!(fallback.0.load(Ordering::SeqCst), 1);
    assert!(
        auto.start("", &VoiceParams::default()).is_err(),
        "empty text is refused before any engine"
    );
    let _ = SystemSay { render_to: None }; // the real fallback type stays constructible
}

#[cfg(unix)]
#[test]
fn an_installed_voice_is_used_through_the_piper_program_and_the_text_goes_through_stdin() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp("piper");
    let m = Models::new(&dir, Arc::new(Fixture::default()));
    // A stand-in `piper` that records its arguments and its input, then writes a file where asked.
    let bin = dir.join("piper-engine/piper/piper");
    std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
    let log = dir.join("log.txt");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\necho \"$@\" > {l}\ncat >> {l}\nwhile [ $# -gt 0 ]; do [ \"$1\" = --output_file ] && : > \"$2\"; shift; done\n",
            l = log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The catalogue's own engine and voice entries decide what counts as installed.
    let voice = CATALOG.iter().find(|e| e.kind == "voice").unwrap();
    std::fs::create_dir_all(dir.join(voice.id)).unwrap();
    for f in voice.files {
        std::fs::write(dir.join(voice.id).join(f.name), vec![0u8; f.bytes as usize]).unwrap();
    }
    assert!(m.piper().is_some());
    let fallback = Arc::new(Counting(AtomicUsize::new(0)));
    let auto = AutoVoice {
        models: m,
        fallback: fallback.clone(),
    };
    let mut u = auto
        .start(
            "Buongiorno\n\n signore [[rate 900]]",
            &VoiceParams::default(),
        )
        .unwrap();
    for _ in 0..100 {
        if !u.is_playing() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    u.stop();
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(
        logged.contains("--model")
            && logged.contains("voice.onnx")
            && logged.contains("--length_scale 1.00"),
        "{logged}"
    );
    assert!(
        logged.contains("Buongiorno signore [[rate 900]]"),
        "one line, as text: {logged}"
    );
    assert_eq!(fallback.0.load(Ordering::SeqCst), 0);
}

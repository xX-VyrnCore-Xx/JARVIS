//! JARVIS core daemon: `jarvisd --data DIR --worker PATH --ipc DIR [--config FILE] [--providers FILE] [--http-port N] [--os-notify] [--exit-with-parent] [--thermal-helper PATH] [--wake-helper PATH] [--mic-helper PATH]`.
//! Runs until SIGTERM/SIGINT, then shuts down gracefully (exit 0). Not installed or loaded by this repo.

use jarvis_core::{policy::Gate, Core, CoreConfig};
use std::path::PathBuf;

fn arg(name: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == name)
        .and_then(|i| a.get(i + 1).cloned())
}

fn die(msg: &str) -> ! {
    eprintln!("jarvisd: {msg}");
    std::process::exit(1)
}

/// `jarvisd service print|install|uninstall|status`: the launchd agent. Printing is always safe;
/// installing and uninstalling change the user's login session and need `--yes`.
fn service(cmd: &str) -> ! {
    use jarvis_core::launchd::{self, Service, SystemLaunchctl};
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| die("HOME is not set"));
    let uid = nix_uid();
    let label = arg("--label").unwrap_or_else(|| "dev.jarvis.core".into());
    let exe = std::env::current_exe().unwrap_or_else(|_| die("cannot find this program"));
    let data = arg("--data").unwrap_or_else(|| {
        home.join("Library/Application Support/JARVIS/data")
            .to_string_lossy()
            .into_owned()
    });
    let ipc = arg("--ipc").unwrap_or_else(|| {
        home.join("Library/Application Support/JARVIS/ipc")
            .to_string_lossy()
            .into_owned()
    });
    let worker = arg("--worker").unwrap_or_else(|| {
        exe.with_file_name("jarvis-worker")
            .to_string_lossy()
            .into_owned()
    });
    let log_dir = arg("--log-dir")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("Library/Logs/JARVIS"));
    let mut args = vec![
        "--data".to_string(),
        data,
        "--worker".into(),
        worker,
        "--ipc".into(),
        ipc,
    ];
    for flag in [
        "--config",
        "--http-port",
        "--thermal-helper",
        "--wake-helper",
        "--mic-helper",
    ] {
        if let Some(v) = arg(flag) {
            args.extend([flag.to_string(), v]);
        }
    }
    let svc = Service {
        label: label.clone(),
        program: exe,
        args,
        log_dir,
    };
    let yes = std::env::args().any(|a| a == "--yes");
    match cmd {
        "print" => {
            svc.validate().unwrap_or_else(|e| die(&e.message));
            print!("{}", svc.plist());
            println!("<!-- would be written to {} and loaded with: launchctl bootstrap gui/{uid} <that file> -->", launchd::agent_path(&home, &label).display());
        }
        "install" | "uninstall" if !yes => die("this changes your login session: review `jarvisd service print`, then repeat with --yes"),
        "install" => {
            let p = launchd::install(&SystemLaunchctl, &home, uid, &svc).unwrap_or_else(|e| die(&e.message));
            println!("installed {} and loaded it into gui/{uid}", p.display());
        }
        "uninstall" => println!("{}", if launchd::uninstall(&SystemLaunchctl, &home, uid, &label).unwrap_or_else(|e| die(&e.message)) { "removed" } else { "nothing was installed" }),
        "status" => println!("{:?}", launchd::status(&SystemLaunchctl, uid, &label)),
        _ => die("usage: jarvisd service print|install|uninstall|status [--label L] [--data DIR] [--worker PATH] [--ipc DIR] [--log-dir DIR] [--wake-helper PATH] [--mic-helper PATH] [--yes]"),
    }
    std::process::exit(0)
}

fn nix_uid() -> u32 {
    // `id -u` keeps this binary free of unsafe code and of another dependency.
    std::process::Command::new("/usr/bin/id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or_else(|| die("cannot determine the user id"))
}

fn main() {
    if let Some(cmd) = std::env::args()
        .nth(1)
        .filter(|a| a == "service")
        .and_then(|_| std::env::args().nth(2))
    {
        service(&cmd);
    }
    let (Some(data), Some(worker), Some(ipc)) = (arg("--data"), arg("--worker"), arg("--ipc"))
    else {
        die("usage: jarvisd --data DIR --worker PATH --ipc DIR [--config FILE] [--http-port N] [--os-notify] [--wake-helper PATH] [--mic-helper PATH]");
    };
    let mut limits = None;
    let thermal_helper = arg("--thermal-helper");
    let mut cfg = CoreConfig::new(&PathBuf::from(data.clone()), &PathBuf::from(worker));
    let mut loaded: Option<jarvis_config::Config> = None;
    let mut config_path: Option<PathBuf> = None;
    if let Some(p) = arg("--config") {
        config_path = Some(PathBuf::from(&p));
        let text = std::fs::read_to_string(&p).unwrap_or_else(|_| die("cannot read config"));
        let c = jarvis_config::load(&text).unwrap_or_else(|e| die(&e.to_string()));
        cfg = cfg.with_limits(&c);
        if c.security.proactive_enabled {
            let month = (c.budget.monthly_limit.max(0.0) * 1_000_000.0) as u64;
            limits = Some(jarvis_core::proactive::Limits {
                max_starts_per_day: 24,
                max_cost_micros_per_day: month / 30,
                monthly_limit_micros: month,
                share_percent: 50,
            });
        }
        loaded = Some(c);
    }
    if let Some(h) = thermal_helper {
        // The precise thermal state from the Swift helper instead of the `pmset` approximation.
        cfg.probe = std::sync::Arc::new(jarvis_host::HelperProbe(PathBuf::from(h)));
    }
    // Owner notifications (incidents, approvals waiting) are in the app (Notices, Approvals). Banners through
    // `osascript` are off unless asked for with `--os-notify`: macOS attributes them to Script Editor, and
    // clicking one opens Script Editor.
    let notifier: std::sync::Arc<dyn jarvis_core::recovery::Notifier> =
        if !std::env::args().any(|a| a == "--os-notify") {
            std::sync::Arc::new(jarvis_core::recovery::LocalNotifier)
        } else {
            std::sync::Arc::new(jarvis_core::notify::OsNotifier::system())
        };
    let core =
        Core::start_with(cfg, Gate::default(), notifier).unwrap_or_else(|e| die(&e.to_string()));
    // API keys entered in the Control Center are kept in the login Keychain (never in a file).
    match jarvis_privacy::keystore::default_store(jarvis_core::ai::KEY_SERVICE) {
        Ok(k) => core.attach_credentials(k),
        Err(e) => eprintln!("keys cannot be stored: {e}"),
    }
    // GitHub (read only): the transport may contact api.github.com and nothing else; it is used only
    // when the owner asks from the Control Center, with the key saved there.
    core.attach_github(std::sync::Arc::new(
        jarvis_gateway::https::HttpsTransport::new(&[jarvis_core::github::HOST]),
    ));
    // Google (read only, Gmail and Calendar): only its four hosts; used when the owner signs in or asks
    // from the Control Center. The sign-in page opens in the owner's browser.
    core.attach_google(
        std::sync::Arc::new(jarvis_gateway::https::HttpsTransport::new(
            &jarvis_core::google::HOSTS,
        )),
        std::sync::Arc::new(jarvis_core::google::SystemOpener),
    );
    // Knowledge: only the folders the owner lists in `knowledge.roots`; nothing is indexed until asked.
    if let Some(c) = loaded.as_ref().filter(|c| !c.knowledge.roots.is_empty()) {
        let roots: Vec<PathBuf> = c.knowledge.roots.iter().map(PathBuf::from).collect();
        match core.attach_knowledge(&roots) {
            Ok(()) => println!("knowledge attached ({} folder(s))", roots.len()),
            Err(e) => eprintln!("knowledge not attached: {e}"),
        }
    }
    // Tools: only the folders listed in `tools.roots`; read-only tools, audited, nothing without them.
    if let Some(c) = loaded.as_ref().filter(|c| !c.tools.roots.is_empty()) {
        let roots: Vec<PathBuf> = c.tools.roots.iter().map(PathBuf::from).collect();
        match core.attach_tools(&roots) {
            Ok(()) => {
                println!("tools attached ({} folder(s))", roots.len());
                // Workflow runs left unfinished by the last stop are picked up again.
                match core.resume_workflows() {
                    Ok(n) if n > 0 => println!("workflows resumed: {n}"),
                    Ok(_) => {}
                    Err(e) => eprintln!("workflows not resumed: {e}"),
                }
            }
            Err(e) => eprintln!("tools not attached: {e}"),
        }
    }
    // NVIDIA NIM (ADR-019, ADR-024): attached only when the configuration asks for it. The key
    // is read from the Keychain at call time; without it, a model or a quota the owner sees why.
    if let Some(c) = loaded.as_ref().filter(|c| c.ai.cloud_enabled) {
        let providers = arg("--providers").map(PathBuf::from).or_else(|| {
            config_path
                .as_ref()
                .map(|p| p.with_file_name("providers.toml"))
        });
        let attached = providers
            .and_then(|p| std::fs::read_to_string(p).ok())
            .ok_or_else(|| "the providers file cannot be read".to_string())
            .and_then(|text| {
                let keys = jarvis_privacy::keystore::default_store(jarvis_core::ai::KEY_SERVICE)
                    .map_err(|e| e.to_string())?;
                let transport =
                    jarvis_gateway::https::HttpsTransport::new(&[jarvis_core::ai::HOST]);
                core.attach_cloud_ai(&c.ai, &text, std::sync::Arc::new(transport), keys)
                    .map_err(|e| e.to_string())
            });
        match attached {
            Ok(()) => println!("AI nvidia-nim attached"),
            Err(e) => eprintln!("AI not attached: {e}"),
        }
    }
    // Speaking (ADR-028): answers asked to be spoken use an installed Piper voice, else the macOS voice.
    // The Control Center downloads voices into `<data>/models` after the owner approves.
    let models = jarvis_core::models::Models::new(
        &PathBuf::from(&data).join("models"),
        std::sync::Arc::new(jarvis_core::models::HttpsFetch),
    );
    core.attach_models(models.clone());
    let speech = std::sync::Arc::new(jarvis_core::speech::Speech::new(
        core.clone(),
        std::sync::Arc::new(jarvis_core::models::AutoVoice {
            models: models.clone(),
            fallback: std::sync::Arc::new(jarvis_core::speech::SystemSay { render_to: None }),
        }),
        None,
    ));
    core.set_speaker(speech.clone());
    let _speech = speech.clone();
    #[cfg(target_os = "macos")]
    if let Some(helper) = arg("--mic-helper")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        use jarvis_core::capture::CaptureSource;
        use jarvis_core::voice::{Deps, ToneWake, VoiceEvent, VoiceInput};
        use std::sync::Arc;
        use std::time::Duration;

        let model_catalog = models.clone();
        let input = Arc::new(VoiceInput::new(
            core.clone(),
            Deps {
                source: Box::new(move || {
                    Box::new(jarvis_core::microphone::MicrophoneSource::new(&helper))
                        as Box<dyn CaptureSource + Send>
                }),
                detector: Box::new(|sensitivity| Box::new(ToneWake::new(sensitivity))),
                recognizer: Box::new(move || {
                    let model = model_catalog.whisper_model().ok_or_else(|| {
                        jarvis_contracts::JarvisError::new(
                            jarvis_contracts::ErrorCode::CapabilityUnavailable,
                            "install the Whisper.cpp model from Control Center before using push-to-talk",
                        )
                    })?;
                    Ok(Box::new(jarvis_core::whisper::WhisperRecognizer::new(
                        &model,
                    )?))
                }),
                sink: speech.clone(),
                no_speech: Duration::from_secs(5),
            },
        ));
        core.set_voice_key(input.clone());
        let voice_core = core.clone();
        std::thread::spawn(move || {
            while let Some(event) = input.next_event(Duration::from_millis(250)) {
                match event {
                    VoiceEvent::Final(text) => {
                        if let Some(project) = voice_project_id(&voice_core) {
                            if let Err(e) = voice_core.converse(&project, None, &text, true) {
                                eprintln!("jarvisd: voice turn failed: {}", e.message);
                            }
                        } else {
                            eprintln!("jarvisd: could not open the Voice project");
                        }
                    }
                    VoiceEvent::Error(message) => {
                        eprintln!("jarvisd: voice input failed: {message}");
                    }
                    _ => {}
                }
            }
        });
        println!("Voice input Whisper.cpp attached");
    }
    // JARVIS speaks up (ADR-029): reminders for waiting decisions, finished tasks, and a briefing once.
    let _attention = core.run_attention(jarvis_core::attention::system_lang());
    // The experimental wake word (ADR-025): the helper runs only while the owner has it switched on.
    let _wake = arg("--wake-helper")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .map(|p| core.run_wake(p));
    // The loopback HTTP API exists only when asked for: `--http-port N` (127.0.0.1 only).
    let http_port = arg("--http-port").map(|p| {
        p.parse::<u16>()
            .unwrap_or_else(|_| die("--http-port must be a port number"))
    });
    let svc = core
        .serve_ipc_with(&PathBuf::from(ipc), "owner", http_port)
        .unwrap_or_else(|_| die("cannot bind ipc"));
    if let Some(a) = svc.http_addr() {
        println!(
            "HTTP http://{a} (send the contents of <ipc dir>/http-token as Authorization: Bearer)"
        );
    }
    if let Some(l) = limits {
        // Scheduled work: due schedules are started (when the owner's switch is on) every few seconds.
        let runner = jarvis_core::proactive::Proactive::new(core.clone(), l);
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let _ = runner.tick(jarvis_contracts::now_unix_ms());
        });
    }
    println!("READY state={}", core.state().as_str());
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|_| die("runtime"));
    // `--exit-with-parent`: a core started by the desktop app must not outlive it, however the app ends
    // (a crash, a kill): when the parent process is gone the core stops. Unix compares the parent
    // process id (launchd adopts an orphan); Windows holds a handle to the parent from the start.
    let mut orphan_check = if std::env::args().any(|a| a == "--exit-with-parent") {
        // Asked to follow the parent but unable to: refuse to run rather than outlive the app.
        Some(parent_watch().unwrap_or_else(|| die("cannot watch the parent process")))
    } else {
        None
    };
    rt.block_on(async {
        let term = terminate_signal();
        let orphaned = async {
            let Some(is_orphan) = orphan_check.as_mut() else {
                return std::future::pending::<()>().await;
            };
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                if is_orphan() {
                    return;
                }
            }
        };
        tokio::select! {
            () = term => {}
            _ = tokio::signal::ctrl_c() => {}
            () = orphaned => {}
        }
    });
    core.shutdown();
    svc.stop("owner");
}

#[cfg(target_os = "macos")]
fn voice_project_id(core: &Core) -> Option<String> {
    let projects = core.list_projects().ok()?;
    let found = projects
        .as_array()?
        .iter()
        .find(|project| project["name"] == "Voice")
        .and_then(|project| project["id"].as_str().map(str::to_string));
    found.or_else(|| core.create_project("Voice").ok())
}

/// A check that says whether the process that started this one has gone; `None` when the platform
/// cannot tell (then the daemon refuses to start with the flag).
#[cfg(unix)]
fn parent_watch() -> Option<Box<dyn FnMut() -> bool + Send>> {
    let parent = std::os::unix::process::parent_id();
    Some(Box::new(move || {
        std::os::unix::process::parent_id() != parent
    }))
}

#[cfg(windows)]
fn parent_watch() -> Option<Box<dyn FnMut() -> bool + Send>> {
    let w = jarvis_winpipe::process::ProcessWatch::parent().ok()?;
    Some(Box::new(move || w.has_ended()))
}

/// Completes when the process is asked to terminate (SIGTERM on Unix); never on Windows, where only
/// Ctrl+C is handled.
async fn terminate_signal() {
    #[cfg(unix)]
    {
        let Ok(mut term) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        else {
            die("signal")
        };
        term.recv().await;
    }
    #[cfg(not(unix))]
    {
        std::future::pending::<()>().await;
    }
}

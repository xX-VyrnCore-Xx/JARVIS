//! Desktop shell: a window around the React UI, and four commands that carry the UI's requests to the
//! core over its authenticated local socket. The UI process has no network access and no file access;
//! this is the only door, and it only opens onto the methods listed in `ALLOWED`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use jarvis_ipc::Client;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Manager as _, State, WindowEvent};
use tauri_plugin_notification::NotificationExt as _;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt as _, Modifiers, Shortcut, ShortcutState};

const ACTOR: &str = "owner";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// What the UI may ask the core to do. Everything else (including turning proactivity on) is refused here.
const ALLOWED: &[&str] = &["ping", "get.snapshot", "get.host", "get.approvals", "get.health", "approval.decide", "task.cancel", "task.pause", "task.resume", "get.projects", "get.project", "get.artifact", "workspace.project.create", "workspace.message.add", "get.permissions", "capture.stop", "voice.press", "voice.release", "get.captions", "conversation.say", "text.polish", "get.voices", "speech.preview", "get.speech", "voice.choose", "get.memory", "memory.forget", "get.policy", "set.policy", "emergency.trip", "emergency.resume", "get.ai", "set.ai.quota", "ai.test", "get.models", "models.request", "models.remove", "get.storage", "storage.clear", "get.realtime", "realtime.set", "get.voice", "voice.wake.request", "update.check", "update.open", "update.signed.check", "update.signed.install", "link.open", "get.knowledge", "get.knowledge.search", "knowledge.sync", "get.tools", "get.tools.audit", "tool.run", "file.request", "folder.request", "folder.remove", "proc.request", "get.proc.result", "folder.cloud", "web.host", "ui.cloud", "ui.deny", "memory.cloud", "calendar.cloud", "mail.cloud", "reminder.done", "get.dot", "get.dot_name", "dot.rename", "get.dot_autonomy", "dot.autonomy", "get.analytics", "analytics.budget", "dot.dismiss", "dot.act", "agentrun.start", "skill.run", "get.skills", "agentrun.stop", "get.agentrun", "get.workflows", "get.agents", "get.learning", "get.credentials", "credential.set", "credential.clear", "github.check", "github.repos", "learning.consent", "learning.delete", "get.devices", "device.request", "agent.request", "device.revoke", "agent.retire", "reconciliation.resolve", "get.google", "google.begin", "google.disconnect", "google.gmail", "google.calendar"];

struct Shell {
    dir: PathBuf,
    streams: Mutex<HashMap<String, Client>>,
    /// The signed update found by the last check (ADR-046). The window can only ask to install this one: it never
    /// names an address or a file.
    pending_update: pending::PendingUpdate,
}

mod pending {
    /// The update the last check found, kept until it is installed or the app quits.
    #[derive(Default)]
    pub struct PendingUpdate(pub std::sync::Mutex<Option<tauri_plugin_updater::Update>>);
}

/// What the window is told about a signed update. `configured` is false until the owner's public key is in the build.
fn update_view(configured: bool, current: &str, found: Option<(&str, Option<&str>)>) -> serde_json::Value {
    match found {
        _ if !configured => serde_json::json!({"configured": false, "available": false, "current": current}),
        None => serde_json::json!({"configured": true, "available": false, "current": current}),
        Some((latest, notes)) => {
            let notes: String = notes.unwrap_or("").chars().filter(|c| !c.is_control() || *c == '\n').take(1_500).collect();
            serde_json::json!({"configured": true, "available": true, "current": current, "latest": latest, "notes": notes})
        }
    }
}

/// The public key of the update signature, from `plugins.updater.pubkey` in the build. Empty until the owner sets it.
fn updater_pubkey(app: &tauri::AppHandle) -> String {
    app.config().plugins.0.get("updater").and_then(|u| u.get("pubkey")).and_then(|k| k.as_str()).unwrap_or("").trim().to_string()
}

/// Checks the release for a newer build signed with the owner's key (ADR-046). Read only.
async fn signed_update_check(app: &tauri::AppHandle, shell: &Shell) -> Result<String, String> {
    use tauri_plugin_updater::UpdaterExt as _;
    let current = app.package_info().version.to_string();
    if updater_pubkey(app).is_empty() {
        return Ok(update_view(false, &current, None).to_string());
    }
    let updater = app.updater().map_err(|_| "UPDATER_UNAVAILABLE".to_string())?;
    let found = updater.check().await.map_err(|_| "UPDATE_CHECK_FAILED".to_string())?;
    let view = update_view(true, &current, found.as_ref().map(|u| (u.version.as_str(), u.body.as_deref())));
    *shell.pending_update.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = found;
    Ok(view.to_string())
}

/// Downloads the update found by the last check, verifies its signature against the built-in key and runs the
/// installer, which restarts the app. Without a prior check, or if the signature does not match, nothing happens.
async fn signed_update_install(shell: &Shell) -> Result<String, String> {
    let update = shell.pending_update.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
    let Some(update) = update else { return Err("NO_UPDATE_CHECKED".into()) };
    update.download_and_install(|_, _| {}, || {}).await.map_err(|_| "UPDATE_INSTALL_FAILED".to_string())?;
    Ok("{\"installed\":true}".to_string())
}

/// Where the app keeps the core's data and socket: the macOS support folder, or `%APPDATA%\JARVIS` on
/// Windows. Pure so that both layouts are tested on any machine.
fn support_dir_for(home: Option<&std::ffi::OsStr>, appdata: Option<&std::ffi::OsStr>, windows: bool) -> PathBuf {
    if windows {
        PathBuf::from(appdata.unwrap_or_default()).join("JARVIS")
    } else {
        PathBuf::from(home.unwrap_or_default()).join("Library/Application Support/JARVIS")
    }
}

fn support_dir() -> PathBuf {
    support_dir_for(std::env::var_os("HOME").as_deref(), std::env::var_os("APPDATA").as_deref(), cfg!(windows))
}

fn ipc_dir() -> PathBuf {
    std::env::var_os("JARVIS_IPC_DIR").map_or_else(|| support_dir().join("ipc"), PathBuf::from)
}

/// The command that starts the core bundled inside this app: `jarvisd` and its helpers sit next to the
/// app's own executable. Only fixed paths inside the bundle are used, never anything the UI supplies.
/// `None` when they are not there (a development run, which uses `JARVIS_IPC_DIR` instead).
fn bundled_core(exe: &Path, support: &Path) -> Option<(PathBuf, Vec<String>)> {
    let bin = exe.parent()?;
    let exe_name = |n: &str| bin.join(format!("{n}{}", std::env::consts::EXE_SUFFIX));
    let (daemon, worker, thermal) = (exe_name("jarvisd"), exe_name("jarvis-worker"), exe_name("jarvis-thermal"));
    if !daemon.is_file() || !worker.is_file() {
        return None;
    }
    let mut args = vec![
        "--data".to_string(),
        support.join("data").display().to_string(),
        "--ipc".to_string(),
        support.join("ipc").display().to_string(),
        "--worker".to_string(),
        worker.display().to_string(),
        // Whatever happens to the app, the core it started goes with it.
        "--exit-with-parent".to_string(),
    ];
    if thermal.is_file() {
        args.push("--thermal-helper".to_string());
        args.push(thermal.display().to_string());
    }
    // The experimental wake word (ADR-025): the core runs this helper only while the owner has switched
    // the wake word on in the Control Center.
    let wake = exe_name("jarvis-wake");
    if wake.is_file() {
        args.push("--wake-helper".to_string());
        args.push(wake.display().to_string());
    }
    // Looking at the owner's windows (ADR-039, Windows): the core runs this helper, one request per run, only
    // when an agent with a screen tool asks.
    let uia = exe_name("jarvis-uia");
    if uia.is_file() {
        args.push("--uia-helper".to_string());
        args.push(uia.display().to_string());
    }
    // The owner's own settings, when they exist: `config/default.toml` (for example to switch on the
    // cloud answer path, which is off otherwise) and `config/providers.toml`, both in the app's support
    // folder. Nothing is created here and nothing is sent anywhere unless the owner wrote it.
    for (flag, file) in [("--config", "default.toml"), ("--providers", "providers.toml")] {
        let p = support.join("config").join(file);
        if p.is_file() {
            args.push(flag.to_string());
            args.push(p.display().to_string());
        }
    }
    Some((daemon, args))
}

/// The settings the app starts with (ADR-024): cloud answers on, one NVIDIA model, no key. They are
/// written only where the owner has no file of their own, and a file the owner edited is never touched.
/// Nothing leaves the Mac until the owner stores a key in the Control Center.
const DEFAULT_CONFIG: &str = include_str!("../../../../config/app/default.toml");
const DEFAULT_PROVIDERS: &str = include_str!("../../../../config/app/providers.toml");
/// The one-model file earlier versions wrote. Its model is no longer in the NVIDIA catalogue.
const OLD_MODEL_LINE: &str = "model = \"meta/llama-3.3-70b-instruct\"";

/// A providers file that still holds the retired default model and has not been given the new entries is the
/// app's own old default: it is replaced, and the old text is kept next to it as `providers.toml.bak`.
/// The three-model file of 0.8.x. Two of its models turned out unusable with a real key (the fast one answers
/// 404, the strong one is too slow), so a file that is still byte-for-byte this one is replaced as well.
const PREVIOUS_DEFAULT: &str = include_str!("../../../../config/app/legacy/providers-v2-gemma-mistral.toml");
/// The 0.8.3 file: three Nemotron models and no spare, replaced by the file with a second choice per tier.
const PREVIOUS_DEFAULT_V3: &str = include_str!("../../../../config/app/legacy/providers-v3-nemotron.toml");

fn same_text(a: &str, b: &str) -> bool {
    a.replace("\r\n", "\n").trim() == b.replace("\r\n", "\n").trim()
}

fn migrate_providers(file: &Path) {
    let Ok(text) = std::fs::read_to_string(file) else { return };
    let retired = text.contains(OLD_MODEL_LINE) && !text.contains("nvidia-nim-fast");
    if retired || same_text(&text, PREVIOUS_DEFAULT) || same_text(&text, PREVIOUS_DEFAULT_V3) {
        let _ = std::fs::write(file.with_extension("toml.bak"), &text);
        let _ = std::fs::write(file, DEFAULT_PROVIDERS);
    }
}

fn write_default_settings(support: &Path) {
    let dir = support.join("config");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    for (file, text) in [("default.toml", DEFAULT_CONFIG), ("providers.toml", DEFAULT_PROVIDERS)] {
        let p = dir.join(file);
        if !p.exists() {
            let _ = std::fs::write(&p, text);
        } else if file == "providers.toml" {
            migrate_providers(&p);
        }
    }
}

/// Start the bundled core unless one already answers on the socket. The returned child is stopped when
/// the app quits; a core the owner runs themselves (or as a launchd agent) is left alone.
fn ensure_core(dir: &Path) -> Option<Child> {
    if Client::connect(dir, ACTOR).is_ok() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    write_default_settings(&support_dir());
    let (daemon, args) = bundled_core(&exe, &support_dir())?;
    std::fs::create_dir_all(support_dir().join("data")).ok()?;
    let mut command = Command::new(daemon);
    // The core's words go to core.log, so a core that does not start leaves something to read.
    let log = std::fs::File::create(core_log_path()).ok();
    let out = log.as_ref().and_then(|f| f.try_clone().ok()).map_or_else(Stdio::null, Stdio::from);
    let err = log.map_or_else(Stdio::null, Stdio::from);
    command.args(args).stdin(Stdio::null()).stdout(out).stderr(err);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.spawn().ok()
}

/// `core.log` in the app's folder: what the core said since it was last started.
fn core_log_path() -> PathBuf {
    support_dir().join("core.log")
}

/// The last `limit` characters of a log as plain text: control characters other than line breaks are dropped.
fn tail_text(text: &str, limit: usize) -> String {
    let clean: String = text.chars().filter(|c| *c == '\n' || !c.is_control()).collect();
    let t = clean.trim();
    let n = t.chars().count();
    if n <= limit { t.to_string() } else { format!("…{}", t.chars().skip(n - limit).collect::<String>()) }
}

/// The end of the core's own log, for the window to show when the core does not answer.
#[tauri::command]
fn core_log_tail() -> String {
    tail_text(&std::fs::read_to_string(core_log_path()).unwrap_or_default(), 600)
}

/// The text of the menu-bar line that shows what waits for the owner.
fn approvals_label(n: usize) -> String {
    match n {
        0 => "Nothing waiting for you".to_string(),
        1 => "1 approval waiting".to_string(),
        n => format!("{n} approvals waiting"),
    }
}

/// The hover text of the tray icon: the state in words (colour alone is never the only cue).
fn tray_tip(n: usize) -> String {
    match n {
        0 => "JARVIS: nothing waiting for you".to_string(),
        1 => "JARVIS: 1 approval waiting".to_string(),
        n => format!("JARVIS: {n} approvals waiting"),
    }
}

/// How many approvals are pending, asked of the core (the menu bar shows a count, never the action: the
/// owner decides only in the window, where the exact action is shown).
fn pending_approvals(dir: &Path) -> Option<usize> {
    let mut c = Client::connect(dir, ACTOR).ok()?;
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), ACTOR, "get.approvals", "", 5_000);
    r.payload = Vec::new();
    let resp = c.call(&r).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&resp.payload).ok()?;
    v.as_array().map(Vec::len)
}

/// How many reminders are waiting in Dot's inbox (ADR-044). Asking also makes the core announce any reminder that
/// came due. Only the count is used: the banner never shows what the reminder says.
fn waiting_reminders(dir: &Path) -> Option<usize> {
    let mut c = Client::connect(dir, ACTOR).ok()?;
    let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), ACTOR, "get.dot", "", 5_000);
    r.payload = Vec::new();
    let resp = c.call(&r).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&resp.payload).ok()?;
    Some(count_reminders(&v))
}

fn count_reminders(v: &serde_json::Value) -> usize {
    v["inbox"].as_array().map_or(0, |a| a.iter().filter(|n| n["kind"] == "reminder").count())
}

fn show_window(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// The push-to-talk key: Control, Option and Space. Held down it listens; let go it ends the utterance.
fn talk_key() -> Shortcut {
    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::Space)
}

/// The emergency stop key (ADR-039): Control, Alt, Shift and Q, from anywhere, even when JARVIS is not in
/// front. It trips the core's emergency stop, which also stops a running agent.
fn kill_key() -> Shortcut {
    Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::KeyQ)
}

/// What the core is told when the kill key goes down.
const KILL_METHOD: &str = "emergency.trip";

/// Trip the emergency stop, off the thread the key arrived on.
fn send_kill(dir: PathBuf) {
    std::thread::spawn(move || {
        if let Ok(mut c) = Client::connect(&dir, ACTOR) {
            let r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), ACTOR, KILL_METHOD, &jarvis_contracts::new_uuid(), 5_000);
            let _ = c.call(&r);
        }
    });
}

/// What the core is told when the key goes down or up.
fn key_method(pressed: bool) -> &'static str {
    if pressed {
        "voice.press"
    } else {
        "voice.release"
    }
}

/// Tell the core about the key, off the thread the key arrived on. A core without a voice engine, or
/// without the microphone permission, answers with an error, which is all the key needs to hear.
fn send_key(dir: PathBuf, pressed: bool) {
    std::thread::spawn(move || {
        if let Ok(mut c) = Client::connect(&dir, ACTOR) {
            let r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), ACTOR, key_method(pressed), &jarvis_contracts::new_uuid(), 5_000);
            let _ = c.call(&r);
        }
    });
}

struct CoreChild(Mutex<Option<Child>>);

/// Ask the core to finish (SIGTERM, which it handles by shutting down cleanly) and kill it only if it
/// has not exited after three seconds.
fn stop_core(child: &mut Child) {
    // Windows has no SIGTERM: the core is ended directly (its store is crash-safe) until it gets a stop request.
    #[cfg(unix)]
    let _ = Command::new("/bin/kill").args(["-TERM", &child.id().to_string()]).status();
    for _ in 0..30 {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// How long the shell waits for the core's answer: a turn of conversation may wait for the cloud model,
/// a sync or a connection check for the network; everything else answers at once.
fn call_wait_ms(method: &str) -> u64 {
    match method {
        "conversation.say" | "ai.test" => 65_000,
        "knowledge.sync" | "update.check" | "github.check" | "github.repos" | "google.gmail" | "google.calendar" => 30_000,
        _ => 10_000,
    }
}

/// What the window is told when the core refused a call: the status code and a short reason.
fn failure_text(status: &str, message: &str) -> String {
    let m: String = message.chars().filter(|c| !c.is_control()).take(300).collect();
    if m.trim().is_empty() { status.to_string() } else { format!("{status}: {}", m.trim()) }
}

fn code(e: &jarvis_contracts::JarvisError) -> String {
    e.code.as_str().to_string()
}

#[tauri::command]
async fn core_call(app: tauri::AppHandle, shell: State<'_, Shell>, method: String, key: String, payload: String) -> Result<String, String> {
    if !ALLOWED.contains(&method.as_str()) || payload.len() > 70_000 || key.len() > 128 {
        return Err("INVALID_ARGUMENT".into());
    }
    // The signed update (ADR-046) is the shell's own business: it never reaches the core.
    match method.as_str() {
        "update.signed.check" => return signed_update_check(&app, &shell).await,
        "update.signed.install" => return signed_update_install(&shell).await,
        _ => {}
    }
    let dir = shell.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut c = Client::connect(&dir, ACTOR).map_err(|e| code(&e))?;
        // The connection starts with a 5 second read limit; a turn of conversation or a sync can take longer.
        let wait = call_wait_ms(&method);
        c.set_read_timeout(Some(Duration::from_millis(wait)));
        let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), ACTOR, &method, &key, i64::try_from(wait).unwrap_or(10_000));
        r.payload = payload.into_bytes();
        let resp = c.call(&r).map_err(|e| code(&e))?;
        if resp.status == "OK" {
            Ok(String::from_utf8_lossy(&resp.payload).into_owned())
        } else {
            // The code, then the core's own words about why (they never carry a provider's reply or the owner's text).
            Err(failure_text(&resp.status, &resp.message))
        }
    })
    .await
    .map_err(|_| "CAPABILITY_UNAVAILABLE".to_string())?
}

#[tauri::command]
async fn core_stream_open(shell: State<'_, Shell>, cursor: u64) -> Result<String, String> {
    let dir = shell.dir.clone();
    let mut c = tauri::async_runtime::spawn_blocking(move || Client::connect(&dir, ACTOR))
        .await
        .map_err(|_| "CAPABILITY_UNAVAILABLE".to_string())?
        .map_err(|e| code(&e))?;
    let mut r = jarvis_ipc::request("sub", ACTOR, "events.subscribe", "", 86_400_000);
    r.payload = cursor.to_string().into_bytes();
    c.subscribe(&r).map_err(|e| code(&e))?;
    c.set_read_timeout(Some(Duration::from_secs(30)));
    let id = jarvis_contracts::new_uuid();
    shell.streams.lock().map_err(|_| "INTERNAL".to_string())?.insert(id.clone(), c);
    Ok(id)
}

/// One frame of an open stream as JSON: `{"frame":...}`, `{"end":true}` or `{"error":...,"refused":bool}`.
#[tauri::command]
async fn core_stream_next(shell: State<'_, Shell>, stream: String) -> Result<String, String> {
    let mut c = shell.streams.lock().map_err(|_| "INTERNAL".to_string())?.remove(&stream).ok_or("UNKNOWN_STREAM")?;
    let (c, out) = tauri::async_runtime::spawn_blocking(move || {
        let out = match c.next_frame() {
            Ok(f) if f.status == "OK" && f.message == "end" => serde_json::json!({"end": true}),
            Ok(f) if f.status == "OK" => serde_json::json!({"frame": serde_json::from_slice::<serde_json::Value>(&f.payload).unwrap_or_default()}),
            Ok(f) => serde_json::json!({"error": f.status, "refused": f.status == "INVALID_ARGUMENT"}),
            Err(e) => serde_json::json!({"error": code(&e), "refused": false}),
        };
        (c, out)
    })
    .await
    .map_err(|_| "CAPABILITY_UNAVAILABLE".to_string())?;
    if out.get("frame").is_some() {
        shell.streams.lock().map_err(|_| "INTERNAL".to_string())?.insert(stream, c);
    }
    Ok(out.to_string())
}

#[tauri::command]
fn core_stream_close(shell: State<'_, Shell>, stream: String) {
    if let Ok(mut m) = shell.streams.lock() {
        if let Some(mut c) = m.remove(&stream) {
            let _ = c.cancel_stream();
        }
    }
}

fn main() {
    let dir = ipc_dir();
    let child = ensure_core(&dir);
    let poll_dir = dir.clone();
    let key_dir = dir.clone();
    let app = tauri::Builder::default()
        .manage(Shell { dir, streams: Mutex::new(HashMap::new()), pending_update: pending::PendingUpdate::default() })
        .manage(CoreChild(Mutex::new(child)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |_app, shortcut, event| {
                    if *shortcut == talk_key() {
                        send_key(key_dir.clone(), event.state() == ShortcutState::Pressed);
                    } else if *shortcut == kill_key() && event.state() == ShortcutState::Pressed {
                        send_kill(key_dir.clone());
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![core_call, core_stream_open, core_stream_next, core_stream_close, core_log_tail])
        // Closing the window hides it: the assistant keeps working from the menu bar. Quit is in the menu.
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(move |app| {
            let open = MenuItem::with_id(app, "open", "Open JARVIS", true, None::<&str>)?;
            let waiting = MenuItem::with_id(app, "waiting", approvals_label(0), true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit JARVIS", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &waiting, &quit])?;
            let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("JARVIS").on_menu_event(|app, event| match event.id.as_ref() {
                // Both the first and the second line lead to the window, where the decision is made.
                "open" | "waiting" => show_window(app),
                "quit" => app.exit(0),
                _ => {}
            });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            let tray = tray.build(app)?;
            // Another program may already own the key: the app still works, the key just does nothing.
            let _ = app.global_shortcut().register(talk_key());
            // The emergency stop must work whenever JARVIS runs; if another program owns the key, the
            // window's own stop buttons still work.
            let _ = app.global_shortcut().register(kill_key());
            let label = waiting.clone();
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut shown = usize::MAX;
                let mut reminders = 0usize;
                loop {
                    // A reminder that came due: one fixed-text banner when the number waiting grows.
                    if let Some(r) = waiting_reminders(&poll_dir) {
                        if r > reminders {
                            let _ = handle.notification().builder().title("JARVIS").body("A reminder is due").show();
                        }
                        reminders = r;
                    }
                    let n = pending_approvals(&poll_dir).unwrap_or(0);
                    if n != shown {
                        let _ = label.set_text(approvals_label(n));
                        let _ = tray.set_tooltip(Some(tray_tip(n)));
                        // A native banner owned by JARVIS itself (not Script Editor): fixed text only, no task
                        // names or paths. It fires when the count of waiting approvals grows.
                        if n > 0 && (shown == usize::MAX || n > shown) {
                            let _ = handle.notification().builder().title("JARVIS").body(approvals_label(n)).show();
                        }
                        shown = n;
                    }
                    std::thread::sleep(Duration::from_secs(5));
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("the desktop shell failed to start");
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            if let Some(c) = handle.try_state::<CoreChild>() {
                if let Ok(mut g) = c.0.lock() {
                    if let Some(mut child) = g.take() {
                        stop_core(&mut child);
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_reminder_notes_are_counted_for_the_banner() {
        let v = serde_json::json!({"inbox": [{"kind": "reminder"}, {"kind": "note"}, {"kind": "reminder"}]});
        assert_eq!(count_reminders(&v), 2);
        assert_eq!(count_reminders(&serde_json::json!({})), 0);
    }

    #[test]
    fn the_tray_hover_text_says_how_many_approvals_wait() {
        assert_eq!(tray_tip(0), "JARVIS: nothing waiting for you");
        assert_eq!(tray_tip(1), "JARVIS: 1 approval waiting");
        assert_eq!(tray_tip(3), "JARVIS: 3 approvals waiting");
    }

    #[test]
    fn first_start_writes_the_default_settings_and_never_overwrites_the_owners_own() {
        let d = std::env::temp_dir().join(format!("jarvis-defaults-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        write_default_settings(&d);
        let cfg = std::fs::read_to_string(d.join("config/default.toml")).unwrap();
        assert!(cfg.contains("cloud_enabled = true"));
        assert!(std::fs::read_to_string(d.join("config/providers.toml")).unwrap().contains("nvidia-nim"));
        std::fs::write(d.join("config/default.toml"), "mine").unwrap();
        write_default_settings(&d);
        assert_eq!(std::fs::read_to_string(d.join("config/default.toml")).unwrap(), "mine");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_retired_default_model_is_replaced_once_with_a_backup_and_an_edited_file_is_left_alone() {
        let d = std::env::temp_dir().join(format!("jarvis-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config")).unwrap();
        let old = include_str!("../../../../config/app/legacy/providers-single-model.toml");
        std::fs::write(d.join("config/providers.toml"), old).unwrap();
        write_default_settings(&d);
        let now = std::fs::read_to_string(d.join("config/providers.toml")).unwrap();
        assert!(now.contains("nvidia-nim-fast") && !now.contains(OLD_MODEL_LINE));
        assert_eq!(std::fs::read_to_string(d.join("config/providers.toml.bak")).unwrap(), old);
        // The owner's own choice of model is never touched.
        let mine = old.replace("meta/llama-3.3-70b-instruct", "my/own-model");
        std::fs::write(d.join("config/providers.toml"), &mine).unwrap();
        write_default_settings(&d);
        assert_eq!(std::fs::read_to_string(d.join("config/providers.toml")).unwrap(), mine);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_unusable_three_model_default_is_replaced_but_an_edited_copy_is_not() {
        let d = std::env::temp_dir().join(format!("jarvis-migrate2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config")).unwrap();
        std::fs::write(d.join("config/providers.toml"), PREVIOUS_DEFAULT).unwrap();
        write_default_settings(&d);
        let now = std::fs::read_to_string(d.join("config/providers.toml")).unwrap();
        assert!(now.contains("model = \"nvidia/nemotron-3.5-bolt-e4b\"") && !now.contains("model = \"google/gemma-3-12b-it\""));
        assert_eq!(std::fs::read_to_string(d.join("config/providers.toml.bak")).unwrap(), PREVIOUS_DEFAULT);
        let mine = PREVIOUS_DEFAULT.replace("model = \"google/gemma-3-12b-it\"", "model = \"my/own-model\"");
        std::fs::write(d.join("config/providers.toml"), &mine).unwrap();
        write_default_settings(&d);
        assert_eq!(std::fs::read_to_string(d.join("config/providers.toml")).unwrap(), mine);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_signed_update_view_says_what_is_missing_and_never_passes_an_address() {
        use super::update_view;
        let off = update_view(false, "0.8.6", Some(("0.9.0", Some("x"))));
        assert_eq!(off, serde_json::json!({"configured": false, "available": false, "current": "0.8.6"}));
        let none = update_view(true, "0.8.6", None);
        assert_eq!(none["available"], false);
        let v = update_view(true, "0.8.6", Some(("0.9.0", Some("Better\u{7} voice\nand more"))));
        assert_eq!(v["latest"], "0.9.0");
        assert_eq!(v["notes"], "Better voice\nand more");
        assert!(v.get("url").is_none() && v.get("signature").is_none());
        let long = "a".repeat(5_000);
        assert_eq!(update_view(true, "0.8.6", Some(("0.9.0", Some(&long))))["notes"].as_str().unwrap().len(), 1_500);
    }

    #[test]
    fn the_two_signed_update_methods_are_the_only_new_doors() {
        assert!(ALLOWED.contains(&"update.signed.check") && ALLOWED.contains(&"update.signed.install"));
    }

    #[test]
    fn the_log_tail_is_plain_text_and_bounded() {
        assert_eq!(tail_text("  ok\n", 600), "ok");
        assert_eq!(tail_text("a\u{1b}[31mb\u{0}c", 600), "a[31mbc");
        let long = format!("{}END", "x".repeat(2_000));
        let t = tail_text(&long, 600);
        assert!(t.starts_with('…') && t.ends_with("END") && t.chars().count() == 601);
        assert_eq!(tail_text("", 600), "");
    }

    #[test]
    fn the_083_default_gets_the_spare_models_with_a_backup() {
        let d = std::env::temp_dir().join(format!("jarvis-migrate3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config")).unwrap();
        std::fs::write(d.join("config/providers.toml"), PREVIOUS_DEFAULT_V3).unwrap();
        write_default_settings(&d);
        let now = std::fs::read_to_string(d.join("config/providers.toml")).unwrap();
        assert!(now.contains("model = \"poolside/laguna-xs-2.1\""));
        assert_eq!(std::fs::read_to_string(d.join("config/providers.toml.bak")).unwrap(), PREVIOUS_DEFAULT_V3);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_app_folder_is_under_application_support_on_a_mac_and_appdata_on_windows() {
        use std::ffi::OsStr;
        let mac = support_dir_for(Some(OsStr::new("/Users/me")), None, false);
        assert_eq!(mac, PathBuf::from("/Users/me/Library/Application Support/JARVIS"));
        let win = support_dir_for(None, Some(OsStr::new("C:\\Users\\me\\AppData\\Roaming")), true);
        let w = win.to_string_lossy();
        assert!(w.starts_with("C:\\Users\\me") && w.ends_with("JARVIS"), "{w}");
    }

    #[test]
    fn the_kill_key_is_control_alt_shift_q_and_trips_the_emergency_stop() {
        assert_eq!(kill_key(), Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT | Modifiers::SHIFT), Code::KeyQ));
        assert_ne!(kill_key(), talk_key());
        assert_eq!(KILL_METHOD, "emergency.trip");
        assert!(ALLOWED.contains(&KILL_METHOD));
    }

    #[test]
    fn the_key_tells_the_core_down_and_up_and_both_are_allowed_to_the_window_process() {
        assert_eq!(key_method(true), "voice.press");
        assert_eq!(key_method(false), "voice.release");
        for m in [key_method(true), key_method(false)] {
            assert!(ALLOWED.contains(&m), "{m} must be callable");
        }
    }

    #[test]
    fn the_window_may_look_at_knowledge_and_tools_and_ask_for_file_changes_but_not_start_other_work() {
        // Owner choice of 2026-12-05: status, search, sync and the audit trail. Owner choice of 2026-12-09
        // (ADR-035) and 2026-12-09 (ADR-036): the window may also run the read-only file tools, ask to run a program and ask for a file change or a
        // folder; every change still waits for the owner's approval in the core. Nothing else opens.
        for m in ["get.knowledge", "get.knowledge.search", "knowledge.sync", "get.tools", "get.tools.audit", "tool.run", "file.request", "folder.request", "folder.remove", "proc.request", "get.proc.result", "folder.cloud", "web.host", "ui.cloud", "agentrun.start", "agentrun.stop", "get.agentrun"] {
            assert!(ALLOWED.contains(&m), "{m} must be callable");
        }
        for m in ["web.request", "web.fetch", "proc.run", "proc.apply", "shell.run", "task.submit", "set.proactive", "tools.attach", "knowledge.attach", "file.apply", "file.write", "file.delete", "folder.add", "approval.grant"] {
            assert!(!ALLOWED.contains(&m), "{m} must stay closed");
        }
    }

    #[test]
    fn the_window_may_view_engines_and_manage_keys_but_never_read_a_key_or_start_work() {
        // Owner request of 2026-12-05: views of workflows, agents and learning, and an API keys section.
        // Keys can be saved and removed from the window; there is no method that returns one.
        for m in ["get.workflows", "get.agents", "get.learning", "get.credentials", "credential.set", "credential.clear", "github.check", "github.repos", "learning.consent", "learning.delete", "get.devices", "device.request", "agent.request", "device.revoke", "agent.retire", "reconciliation.resolve", "get.google", "google.begin", "google.disconnect", "google.gmail", "google.calendar"] {
            assert!(ALLOWED.contains(&m), "{m} must be callable");
        }
        for m in ["workflow.start", "agent.create", "agent.approve", "device.pair", "device.approve", "learning.collect", "learning.dataset", "learning.activate", "credential.get", "credential.read", "get.credential", "github.create", "github.push", "github.issue", "github.comment", "github.merge", "google.token", "google.send", "google.write", "google.callback", "gmail.send", "gmail.read", "calendar.create", "calendar.delete"] {
            assert!(!ALLOWED.contains(&m), "{m} must stay closed");
        }
    }

    #[test]
    fn the_menu_bar_shows_a_count_and_never_an_action() {
        assert_eq!(approvals_label(0), "Nothing waiting for you");
        assert_eq!(approvals_label(1), "1 approval waiting");
        assert_eq!(approvals_label(3), "3 approvals waiting");
    }

    #[test]
    fn the_bundled_core_is_found_next_to_the_app_and_nowhere_else() {
        let d = std::env::temp_dir().join(format!("jshell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("jarvis-desktop");
        assert!(bundled_core(&exe, Path::new("/s")).is_none(), "nothing bundled: a development run");
        std::fs::write(d.join(format!("{}{}", "jarvisd", std::env::consts::EXE_SUFFIX)), b"x").unwrap();
        assert!(bundled_core(&exe, Path::new("/s")).is_none(), "the worker is needed too");
        std::fs::write(d.join(format!("{}{}", "jarvis-worker", std::env::consts::EXE_SUFFIX)), b"x").unwrap();
        let (cmd, args) = bundled_core(&exe, Path::new("/s")).unwrap();
        assert_eq!(cmd, d.join(format!("{}{}", "jarvisd", std::env::consts::EXE_SUFFIX)));
        // The separator is the platform's: `/` on macOS, `\` on Windows.
        let sub = |n: &str| Path::new("/s").join(n).display().to_string();
        assert_eq!(&args[..4], ["--data".to_string(), sub("data"), "--ipc".to_string(), sub("ipc")]);
        assert!(args.contains(&"--exit-with-parent".to_string()));
        assert!(!args.contains(&"--thermal-helper".to_string()));
        std::fs::write(d.join(format!("{}{}", "jarvis-thermal", std::env::consts::EXE_SUFFIX)), b"x").unwrap();
        assert!(bundled_core(&exe, Path::new("/s")).unwrap().1.contains(&"--thermal-helper".to_string()));
        assert!(args.iter().all(|a| !a.contains("..")), "{args:?}");
        // The wake-word helper is passed only when it is bundled.
        assert!(!args.contains(&"--wake-helper".to_string()));
        std::fs::write(d.join(format!("{}{}", "jarvis-wake", std::env::consts::EXE_SUFFIX)), b"x").unwrap();
        let w = bundled_core(&exe, Path::new("/s")).unwrap().1;
        let at = w.iter().position(|a| a == "--wake-helper").unwrap();
        assert_eq!(w[at + 1], d.join(format!("{}{}", "jarvis-wake", std::env::consts::EXE_SUFFIX)).display().to_string());
        assert!(!ALLOWED.contains(&"set.voice"), "the window can never switch the microphone on by itself");
        assert!(ALLOWED.contains(&"voice.wake.request") && ALLOWED.contains(&"get.voice"));
        // The owner's settings are passed only when the files exist.
        assert!(!args.contains(&"--config".to_string()));
        let s = d.join("support");
        std::fs::create_dir_all(s.join("config")).unwrap();
        std::fs::write(s.join("config/default.toml"), b"x").unwrap();
        let with = bundled_core(&exe, &s).unwrap().1;
        let at = with.iter().position(|a| a == "--config").unwrap();
        assert_eq!(with[at + 1], s.join("config").join("default.toml").display().to_string());
        assert!(!with.contains(&"--providers".to_string()));
    }

    #[test]
    fn a_refusal_carries_its_reason_to_the_window_without_control_characters() {
        assert_eq!(failure_text("CAPABILITY_UNAVAILABLE", ""), "CAPABILITY_UNAVAILABLE");
        assert_eq!(failure_text("CAPABILITY_UNAVAILABLE", "the key was rejected\n"), "CAPABILITY_UNAVAILABLE: the key was rejected");
        assert_eq!(failure_text("X", &"a".repeat(900)).chars().count(), 303);
    }

    #[test]
    fn a_turn_of_conversation_may_wait_for_the_model_and_other_calls_answer_at_once() {
        assert_eq!(call_wait_ms("conversation.say"), 65_000);
        assert_eq!(call_wait_ms("knowledge.sync"), 30_000);
        assert_eq!(call_wait_ms("get.snapshot"), 10_000);
    }
}

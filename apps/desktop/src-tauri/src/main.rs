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
use tauri::State;

const ACTOR: &str = "owner";
/// What the UI may ask the core to do. Everything else (including turning proactivity on) is refused here.
const ALLOWED: &[&str] = &["ping", "get.snapshot", "get.host", "get.approvals", "get.health", "approval.decide", "task.cancel", "task.pause", "task.resume", "get.projects", "get.project", "get.artifact", "workspace.project.create", "workspace.message.add", "get.permissions", "capture.stop"];

struct Shell {
    dir: PathBuf,
    streams: Mutex<HashMap<String, Client>>,
}

fn ipc_dir() -> PathBuf {
    std::env::var_os("JARVIS_IPC_DIR").map_or_else(
        || {
            let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
            home.join("Library/Application Support/JARVIS/ipc")
        },
        PathBuf::from,
    )
}

/// Where the app keeps the core's data and socket.
fn support_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/JARVIS")
}

/// The command that starts the core bundled inside this app: `jarvisd` and its helpers sit next to the
/// app's own executable. Only fixed paths inside the bundle are used, never anything the UI supplies.
/// `None` when they are not there (a development run, which uses `JARVIS_IPC_DIR` instead).
fn bundled_core(exe: &Path, support: &Path) -> Option<(PathBuf, Vec<String>)> {
    let bin = exe.parent()?;
    let (daemon, worker, thermal) = (bin.join("jarvisd"), bin.join("jarvis-worker"), bin.join("jarvis-thermal"));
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
    Some((daemon, args))
}

/// Start the bundled core unless one already answers on the socket. The returned child is stopped when
/// the app quits; a core the owner runs themselves (or as a launchd agent) is left alone.
fn ensure_core(dir: &Path) -> Option<Child> {
    if Client::connect(dir, ACTOR).is_ok() {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let (daemon, args) = bundled_core(&exe, &support_dir())?;
    std::fs::create_dir_all(support_dir().join("data")).ok()?;
    Command::new(daemon).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

struct CoreChild(Mutex<Option<Child>>);

/// Ask the core to finish (SIGTERM, which it handles by shutting down cleanly) and kill it only if it
/// has not exited after three seconds.
fn stop_core(child: &mut Child) {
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

fn code(e: &jarvis_contracts::JarvisError) -> String {
    e.code.as_str().to_string()
}

#[tauri::command]
async fn core_call(shell: State<'_, Shell>, method: String, key: String, payload: String) -> Result<String, String> {
    if !ALLOWED.contains(&method.as_str()) || payload.len() > 70_000 || key.len() > 128 {
        return Err("INVALID_ARGUMENT".into());
    }
    let dir = shell.dir.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut c = Client::connect(&dir, ACTOR).map_err(|e| code(&e))?;
        let mut r = jarvis_ipc::request(&jarvis_contracts::new_uuid(), ACTOR, &method, &key, 10_000);
        r.payload = payload.into_bytes();
        let resp = c.call(&r).map_err(|e| code(&e))?;
        if resp.status == "OK" {
            Ok(String::from_utf8_lossy(&resp.payload).into_owned())
        } else {
            Err(resp.status)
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
    let app = tauri::Builder::default()
        .manage(Shell { dir, streams: Mutex::new(HashMap::new()) })
        .manage(CoreChild(Mutex::new(child)))
        .invoke_handler(tauri::generate_handler![core_call, core_stream_open, core_stream_next, core_stream_close])
        .build(tauri::generate_context!())
        .expect("the desktop shell failed to start");
    app.run(|handle, event| {
        if let tauri::RunEvent::Exit = event {
            use tauri::Manager as _;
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
    fn the_bundled_core_is_found_next_to_the_app_and_nowhere_else() {
        let d = std::env::temp_dir().join(format!("jshell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let exe = d.join("jarvis-desktop");
        assert!(bundled_core(&exe, Path::new("/s")).is_none(), "nothing bundled: a development run");
        std::fs::write(d.join("jarvisd"), b"x").unwrap();
        assert!(bundled_core(&exe, Path::new("/s")).is_none(), "the worker is needed too");
        std::fs::write(d.join("jarvis-worker"), b"x").unwrap();
        let (cmd, args) = bundled_core(&exe, Path::new("/s")).unwrap();
        assert_eq!(cmd, d.join("jarvisd"));
        assert_eq!(&args[..4], ["--data", "/s/data", "--ipc", "/s/ipc"]);
        assert!(args.contains(&"--exit-with-parent".to_string()));
        assert!(!args.contains(&"--thermal-helper".to_string()));
        std::fs::write(d.join("jarvis-thermal"), b"x").unwrap();
        assert!(bundled_core(&exe, Path::new("/s")).unwrap().1.contains(&"--thermal-helper".to_string()));
        assert!(args.iter().all(|a| !a.contains("..")), "{args:?}");
    }
}

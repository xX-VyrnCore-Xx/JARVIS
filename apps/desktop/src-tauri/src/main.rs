//! Desktop shell: a window around the React UI, and four commands that carry the UI's requests to the
//! core over its authenticated local socket. The UI process has no network access and no file access;
//! this is the only door, and it only opens onto the methods listed in `ALLOWED`.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use jarvis_ipc::Client;
use std::collections::HashMap;
use std::path::PathBuf;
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
    tauri::Builder::default()
        .manage(Shell { dir: ipc_dir(), streams: Mutex::new(HashMap::new()) })
        .invoke_handler(tauri::generate_handler![core_call, core_stream_open, core_stream_next, core_stream_close])
        .run(tauri::generate_context!())
        .expect("the desktop shell failed to start");
}

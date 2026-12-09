//! Reading other programs' windows and doing a few approved actions on them through Windows UI Automation
//! (ADR-039). This crate is one of the three allowed to use `unsafe` (the COM calls and `SendInput`). It is run as the separate program `jarvis-uia`
//! by the core, one request per run, so a crash in a COM call never takes the core down. It decides
//! nothing: the core checks the program, the window and the answer again.

use jarvis_uiwire::{
    encode_ack, encode_elements, encode_error, encode_idle, encode_windows, Request,
};

#[cfg(windows)]
mod frame;
#[cfg(windows)]
mod uia;

#[cfg(windows)]
pub use frame::frame;
#[cfg(windows)]
pub use uia::{act, idle_ms, list_windows, read_tree};

#[cfg(not(windows))]
pub fn list_windows() -> Result<Vec<jarvis_uiwire::Window>, String> {
    Err("UI Automation exists only on Windows".into())
}

#[cfg(not(windows))]
pub fn read_tree(_window: &str) -> Result<Vec<jarvis_uiwire::Element>, String> {
    Err("UI Automation exists only on Windows".into())
}

#[cfg(not(windows))]
pub fn idle_ms() -> Result<u64, String> {
    Err("UI Automation exists only on Windows".into())
}

#[cfg(not(windows))]
pub fn act(
    _window: &str,
    _action: &jarvis_uiwire::Action,
    _control: &str,
    _name: &str,
) -> Result<(), String> {
    Err("UI Automation exists only on Windows".into())
}

#[cfg(not(windows))]
pub fn frame(_window: &str, _ms: u64) -> Result<(), String> {
    Err("the frame exists only on Windows".into())
}

/// The answer line for one request.
pub fn handle(r: &Request) -> String {
    match r {
        Request::Windows => {
            list_windows().map_or_else(|e| encode_error(&e), |w| encode_windows(&w))
        }
        Request::Idle => idle_ms().map_or_else(|e| encode_error(&e), encode_idle),
        Request::Tree(w) => read_tree(w).map_or_else(|e| encode_error(&e), |t| encode_elements(&t)),
        Request::Frame { window, ms } => match frame(window, *ms) {
            Ok(()) => encode_ack(Ok(())),
            Err(why) => encode_ack(Err(&why)),
        },
        Request::Act {
            window,
            action,
            control,
            name,
        } => match act(window, action, control, name) {
            Ok(()) => encode_ack(Ok(())),
            Err(why) => encode_ack(Err(&why)),
        },
    }
}

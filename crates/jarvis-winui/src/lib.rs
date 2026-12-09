//! Reading other programs' windows through Windows UI Automation (ADR-039). This crate is one of the three
//! allowed to use `unsafe` (the COM calls); it only reads. It is run as the separate program `jarvis-uia`
//! by the core, one request per run, so a crash in a COM call never takes the core down. It decides
//! nothing: the core checks the program, the window and the answer again.

use jarvis_uiwire::{encode_elements, encode_error, encode_windows, Request};

#[cfg(windows)]
mod uia;

#[cfg(windows)]
pub use uia::{list_windows, read_tree};

#[cfg(not(windows))]
pub fn list_windows() -> Result<Vec<jarvis_uiwire::Window>, String> {
    Err("UI Automation exists only on Windows".into())
}

#[cfg(not(windows))]
pub fn read_tree(_window: &str) -> Result<Vec<jarvis_uiwire::Element>, String> {
    Err("UI Automation exists only on Windows".into())
}

/// The answer line for one request.
pub fn handle(r: &Request) -> String {
    match r {
        Request::Windows => {
            list_windows().map_or_else(|e| encode_error(&e), |w| encode_windows(&w))
        }
        Request::Tree(w) => read_tree(w).map_or_else(|e| encode_error(&e), |t| encode_elements(&t)),
        // Slice 8b-3 adds the real actions; until then the helper refuses every one.
        Request::Act { .. } => encode_error("acting on windows is not available yet"),
    }
}

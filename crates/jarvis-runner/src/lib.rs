//! The macOS program runner (ADR-042).
//!
//! The core starts `jarvis-runner` inside the App Sandbox. The core sends the granted folder as a
//! bounded stream of files on stdin; the runner unpacks it under its own container, runs the program
//! there, and sends back the outcome and the files that changed on stdout. Everything in this crate
//! is safe Rust and testable on any Unix system; only the sandbox itself needs macOS.

#![cfg(unix)]

pub mod client;
pub mod protocol;
pub mod run;
pub mod stream;

pub use run::{run_job, user_process_count, Job, Outcome};
pub use stream::{Entry, Kind, Limits, StreamError};

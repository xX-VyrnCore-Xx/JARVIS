//! Tool registry and catalog (M5 slice S1, REQ-TOOLS-SKILLS-001/002): manifests with typed
//! schemas, the catalog of twenty categories with an explicit status, and a dispatcher that
//! validates, authorizes, isolates and verifies every call. Output is always untrusted data.

pub mod catalog;
pub mod files;
pub mod manifest;
pub mod proc;
pub mod registry;
pub mod schema;
/// Looking at windows (ADR-039): the policy and the wire format live in `jarvis-uiwire`.
pub mod ui {
    pub use jarvis_uiwire::*;
}
pub mod web;

pub use catalog::{builtin_catalog, Category};
pub use manifest::{Effects, Manifest, Status};
pub use registry::{builtin, Call, Executor, FsList, Output, Registry};

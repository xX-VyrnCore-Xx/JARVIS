//! Cognitive pipeline (M2 slice S6): perception, retrieval, structured planning with bounded
//! replanning, and verification. Model output and retrieved content are *data*: every action that
//! derives from them carries untrusted provenance into the core's single authorization gate, which
//! decides deterministically (REQ-COGNITIVE-001/002, REQ-SECURITY-001).

pub mod perception;
pub mod pipeline;
pub mod plan;
pub mod retrieval;
pub mod run;
pub mod verify;

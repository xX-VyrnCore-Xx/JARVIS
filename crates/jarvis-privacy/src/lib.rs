//! Privacy controls (M1 slice S7): data classification and redaction, egress policy, redacting log,
//! native key storage, authenticated encryption and user-controlled connectors.

pub mod at_rest;
pub mod classify;
pub mod connector;
pub mod crypto;
pub mod egress;
pub mod keystore;
pub mod log;
pub mod patterns;

pub use classify::{Class, Classifier};

//! Integration catalog and connector runtime (M5 slice S7, REQ-INTEGRATIONS-001/002). The catalog
//! declares the 15 domains and what each could do; the runtime wraps the revocable connectors of
//! `jarvis-privacy` with token refresh, rate-limit handling, a circuit breaker and ordered fallback.
//! Nothing here talks to a network: a `Transport` is supplied by the caller (tests use recorded
//! replies), and credentials stay in the key store.

mod catalog;
mod runtime;

pub use catalog::{catalog, Access, Capability, Domain, Status};
pub use runtime::{Candidate, Circuit, Health, Policy, Reply, Runtime, Transport};

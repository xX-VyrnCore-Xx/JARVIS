//! AI gateway (M2 slice S1): provider adapters over a transport, a registry, routing with privacy,
//! capability, availability and budget filters, circuit breakers, bounded retry and failover.

pub mod adapter;
pub mod breaker;
pub mod budget;
pub mod codec;
pub mod credits;
pub mod gateway;
pub mod https;
pub mod identity;
pub mod local;
pub mod registry;
pub mod router;
pub mod selfmodel;
pub mod sse;
pub mod transport;
pub mod types;
pub mod web_net;

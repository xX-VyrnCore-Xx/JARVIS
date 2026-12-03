use crate::catalog::Access;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::connector::{Backend, Connectors};
use jarvis_privacy::keystore::KeyStore;
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension};
use std::cell::RefCell;

/// What a service answered (recorded fixtures in tests).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Ok(String),
    /// HTTP 429, with the `Retry-After` the service gave, if any.
    RateLimited {
        retry_after_ms: Option<u64>,
    },
    /// The credential was refused (401): try a refresh.
    Unauthorized,
    Failed,
}

/// The wire to one service. The runtime owns every decision around it.
pub trait Transport {
    fn call(&self, credential: &[u8], resource: &str) -> Reply;
    fn refresh(&self, credential: &[u8]) -> Result<Vec<u8>, String>;
}

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    /// Consecutive failures that open the circuit.
    pub failure_threshold: u32,
    pub cooldown_ms: u64,
    pub base_backoff_ms: u64,
    pub max_backoff_ms: u64,
    pub max_retry_after_ms: u64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            failure_threshold: 5,
            cooldown_ms: 30_000,
            base_backoff_ms: 1_000,
            max_backoff_ms: 60_000,
            max_retry_after_ms: 3_600_000,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Circuit {
    Closed,
    Open,
    HalfOpen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    pub circuit: Circuit,
    pub failures: u32,
    /// When the service asked to be left alone until, if that is still in the future.
    pub retry_not_before_ms: Option<i64>,
}

pub struct Candidate<'a> {
    pub name: &'a str,
    pub access: Access,
    pub transport: &'a dyn Transport,
}

pub struct Runtime<'a> {
    store: &'a Store,
    keys: &'a dyn KeyStore,
    policy: Policy,
}

#[derive(Debug, Clone)]
struct Row {
    circuit: String,
    failures: u32,
    opened_at: Option<i64>,
    not_before: Option<i64>,
    rate_hits: u32,
}

impl Default for Row {
    fn default() -> Self {
        Self {
            circuit: "CLOSED".into(),
            failures: 0,
            opened_at: None,
            not_before: None,
            rate_hits: 0,
        }
    }
}

fn err(code: ErrorCode, m: &str) -> JarvisError {
    JarvisError::new(code, m)
}

fn load(t: &rusqlite::Connection, name: &str) -> rusqlite::Result<Row> {
    Ok(t.query_row(
        "SELECT circuit, failures, opened_at, not_before, rate_hits FROM connector_health WHERE name=?1",
        [name],
        |r| {
            Ok(Row {
                circuit: r.get(0)?,
                failures: r.get(1)?,
                opened_at: r.get(2)?,
                not_before: r.get(3)?,
                rate_hits: r.get(4)?,
            })
        },
    )
    .optional()?
    .unwrap_or_default())
}

fn save(t: &rusqlite::Connection, name: &str, r: &Row) -> rusqlite::Result<()> {
    t.execute(
        "INSERT INTO connector_health(name, circuit, failures, opened_at, not_before, rate_hits)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(name) DO UPDATE SET circuit=?2, failures=?3, opened_at=?4, not_before=?5, rate_hits=?6",
        params![name, r.circuit, r.failures, r.opened_at, r.not_before, r.rate_hits],
    )?;
    Ok(())
}

fn ms(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// What the adapter saw, so the caller can tell a refusal by the connector layer from a reply.
enum Seen {
    Gated(JarvisError),
    Unauthorized,
    Reply(JarvisError),
}

struct Adapter<'r, 'a> {
    rt: &'r Runtime<'a>,
    name: &'r str,
    t: &'r dyn Transport,
    now: i64,
    seen: RefCell<Option<Seen>>,
}

impl Backend for Adapter<'_, '_> {
    fn fetch(&self, credential: &[u8], resource: &str) -> Result<String, String> {
        let rt = self.rt;
        if let Err(e) = rt.gate(self.name, self.now) {
            *self.seen.borrow_mut() = Some(Seen::Gated(e));
            return Err("gated".into());
        }
        match self.t.call(credential, resource) {
            Reply::Ok(s) => {
                let _ = rt.update(self.name, |r| *r = Row::default());
                Ok(s)
            }
            Reply::Unauthorized => {
                *self.seen.borrow_mut() = Some(Seen::Unauthorized);
                Err("unauthorized".into())
            }
            Reply::RateLimited { retry_after_ms } => {
                let p = rt.policy;
                let _ = rt.update(self.name, |r| {
                    r.rate_hits = r.rate_hits.saturating_add(1);
                    let shift = (r.rate_hits - 1).min(30);
                    let backoff = p
                        .base_backoff_ms
                        .saturating_mul(1u64 << shift)
                        .min(p.max_backoff_ms);
                    let wait = retry_after_ms.unwrap_or(backoff).min(p.max_retry_after_ms);
                    r.not_before = Some(self.now.saturating_add(ms(wait)));
                    // The service answered, so a probe that was rate limited closes the circuit.
                    if r.circuit == "HALF_OPEN" {
                        r.circuit = "CLOSED".into();
                        r.failures = 0;
                        r.opened_at = None;
                    }
                });
                *self.seen.borrow_mut() = Some(Seen::Reply(err(
                    ErrorCode::ResourceExhausted,
                    "the service asked to slow down",
                )));
                Err("rate limited".into())
            }
            Reply::Failed => {
                let p = rt.policy;
                let _ = rt.update(self.name, |r| rt.fail(r, p, self.now));
                *self.seen.borrow_mut() = Some(Seen::Reply(err(
                    ErrorCode::CapabilityUnavailable,
                    "the service failed",
                )));
                Err("failed".into())
            }
        }
    }
}

impl<'a> Runtime<'a> {
    pub fn new(store: &'a Store, keys: &'a dyn KeyStore, policy: Policy) -> Self {
        Self {
            store,
            keys,
            policy,
        }
    }

    fn connectors(&self) -> Connectors<'a> {
        Connectors {
            store: self.store,
            keys: self.keys,
        }
    }

    fn update(&self, name: &str, f: impl FnOnce(&mut Row)) -> Result<(), JarvisError> {
        self.store.write(|t| {
            let mut r = load(t, name)?;
            f(&mut r);
            save(t, name, &r)
        })
    }

    #[allow(clippy::unused_self)]
    fn fail(&self, r: &mut Row, p: Policy, now: i64) {
        r.failures = r.failures.saturating_add(1);
        if r.circuit == "HALF_OPEN" || r.failures >= p.failure_threshold {
            r.circuit = "OPEN".into();
            r.opened_at = Some(now);
        }
    }

    /// Decide whether a call may reach the service now. An open circuit lets one probe through
    /// once the cooldown is over; while that probe is out, others wait.
    fn gate(&self, name: &str, now: i64) -> Result<(), JarvisError> {
        let cool = ms(self.policy.cooldown_ms);
        self.store.write(|t| {
            let mut r = load(t, name)?;
            if r.not_before.is_some_and(|nb| now < nb) {
                return Ok(Err(err(
                    ErrorCode::ResourceExhausted,
                    "rate limited: wait for the service's retry time",
                )));
            }
            if r.circuit != "CLOSED" {
                let since = r.opened_at.unwrap_or(i64::MIN);
                if now.saturating_sub(since) < cool {
                    return Ok(Err(err(
                        ErrorCode::ResourceExhausted,
                        "circuit open: the service is failing",
                    )));
                }
                r.circuit = "HALF_OPEN".into();
                r.opened_at = Some(now);
                save(t, name, &r)?;
            }
            Ok(Ok(()))
        })?
    }

    pub fn health(&self, name: &str, now: i64) -> Result<Health, JarvisError> {
        let r = self.store.read(|c| load(c, name))?;
        let cool = ms(self.policy.cooldown_ms);
        let circuit = match r.circuit.as_str() {
            "OPEN" if now.saturating_sub(r.opened_at.unwrap_or(i64::MIN)) >= cool => {
                Circuit::HalfOpen
            }
            "OPEN" => Circuit::Open,
            "HALF_OPEN" => Circuit::HalfOpen,
            _ => Circuit::Closed,
        };
        Ok(Health {
            circuit,
            failures: r.failures,
            retry_not_before_ms: r.not_before.filter(|nb| *nb > now),
        })
    }

    pub fn revoke(&self, name: &str) -> Result<bool, JarvisError> {
        self.connectors().revoke(name)
    }

    /// One call through a connector: access first (a revoked connector is refused whatever its
    /// circuit says), then the retry and breaker state, then the service.
    pub fn call(
        &self,
        name: &str,
        scope: &str,
        resource: &str,
        t: &dyn Transport,
        now: i64,
    ) -> Result<String, JarvisError> {
        let mut refreshed = false;
        loop {
            let ad = Adapter {
                rt: self,
                name,
                t,
                now,
                seen: RefCell::new(None),
            };
            let r = self.connectors().fetch(name, scope, resource, &ad);
            let seen = ad.seen.into_inner();
            match (r, seen) {
                (Ok(s), _) => return Ok(s),
                (Err(e), None) => return Err(e),
                (Err(_), Some(Seen::Gated(e) | Seen::Reply(e))) => return Err(e),
                (Err(_), Some(Seen::Unauthorized)) => {
                    let denied = || {
                        err(
                            ErrorCode::PermissionDenied,
                            "the service refused the credential",
                        )
                    };
                    if refreshed {
                        let p = self.policy;
                        let _ = self.update(name, |r| self.fail(r, p, now));
                        return Err(denied());
                    }
                    refreshed = true;
                    let id = format!("connector:{name}");
                    let fresh = self.keys.get(&id).ok().and_then(|old| t.refresh(&old).ok());
                    let Some(fresh) = fresh else {
                        let p = self.policy;
                        let _ = self.update(name, |r| self.fail(r, p, now));
                        return Err(denied());
                    };
                    self.keys.put(&id, &fresh)?;
                }
            }
        }
    }

    /// Try the candidates by access order: official API, then accessibility, then computer use
    /// (only when authorized). A denial stops the request; other failures move to the next path.
    pub fn call_with_fallback<'c>(
        &self,
        candidates: &[Candidate<'c>],
        scope: &str,
        resource: &str,
        computer_use_authorized: bool,
        now: i64,
    ) -> Result<(String, &'c str), JarvisError> {
        if candidates.is_empty() {
            return Err(err(ErrorCode::InvalidArgument, "no connector to try"));
        }
        let mut order: Vec<&Candidate<'c>> = candidates
            .iter()
            .filter(|c| computer_use_authorized || c.access != Access::ComputerUse)
            .collect();
        order.sort_by_key(|c| c.access.rank());
        let mut last = err(ErrorCode::CapabilityUnavailable, "no permitted access path");
        for c in order {
            match self.call(c.name, scope, resource, c.transport, now) {
                Ok(data) => return Ok((data, c.name)),
                Err(e) if e.code == ErrorCode::PermissionDenied => return Err(e),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

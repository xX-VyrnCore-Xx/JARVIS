//! Delegation (M9, REQ-DEVICES-003): the core hands an approved device a bounded grant (one
//! capability, a scope, an expiry and a number of uses); the device runs the local capability and
//! returns a signed result. A device that cannot reach the core still runs what it holds locally,
//! but an operation only the core can perform is refused with the reason, never queued; whatever
//! it did offline is reconciled when it reconnects, judged by the grant as it stood at that time.

use crate::{fresh_nonce, Devices, OWNER};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::patterns::secret_spans;
use jarvis_security::provenance;
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

pub const MAX_GRANT_TTL_MS: i64 = 86_400_000;
pub const MAX_GRANT_USES: i64 = 100;
const MAX_OUTPUT: usize = 64 * 1024;

fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}
fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

/// What a device signs to return a result.
pub fn result_message(grant: &str, at: i64, output: &str) -> Vec<u8> {
    let h: String = Sha256::digest(output.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("jarvis-device-result|{grant}|{at}|{h}").into_bytes()
}

/// What the owner asks to hand a device.
#[derive(Clone, Copy, Debug)]
pub struct GrantRequest<'a> {
    pub device: &'a str,
    pub capability: &'a str,
    pub scope: &'a str,
    pub ttl_ms: i64,
    pub max_uses: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub id: String,
    pub device: String,
    pub capability: String,
    pub scope: String,
    pub expires_at: i64,
    pub max_uses: i64,
    pub uses: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub grant: String,
    pub at: i64,
    pub output: String,
}

pub struct Delegation<'a> {
    store: &'a Store,
    devices: Devices<'a>,
}

impl<'a> Delegation<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self {
            store,
            devices: Devices::new(store),
        }
    }

    /// Owner only (the core acts for the owner). The device must hold the capability.
    pub fn issue(
        &self,
        actor: &str,
        req: &GrantRequest<'_>,
        now: i64,
    ) -> Result<Grant, JarvisError> {
        let GrantRequest {
            device,
            capability,
            scope,
            ttl_ms,
            max_uses,
        } = *req;
        if actor != OWNER {
            return Err(denied("only the owner issues a grant"));
        }
        if ttl_ms <= 0 || ttl_ms > MAX_GRANT_TTL_MS || max_uses <= 0 || max_uses > MAX_GRANT_USES {
            return Err(invalid("a grant is for a short time and a few uses"));
        }
        if scope.len() > 200 || !secret_spans(scope).is_empty() {
            return Err(invalid("scope is a short description, never a secret"));
        }
        let d = self.devices.authorize(device, now)?;
        if !d.capabilities.iter().any(|c| c == capability) {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "the device does not offer this capability",
            ));
        }
        let id = format!("grant-{}", fresh_nonce()?);
        let g = Grant {
            id,
            device: device.to_string(),
            capability: capability.to_string(),
            scope: scope.to_string(),
            expires_at: now + ttl_ms,
            max_uses,
            uses: 0,
        };
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO dev_grants(id, device_id, capability, scope, issued_at, expires_at, max_uses, uses) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                params![g.id, g.device, g.capability, g.scope, now, g.expires_at, g.max_uses],
            )
            .map(|_| ())
        })?;
        Ok(g)
    }

    /// A signed result. `at` is when the device produced it: during a grant's life but possibly
    /// before a reconnect. The device must be approved now, the signature must be its own, and
    /// each result spends one use.
    pub fn submit(
        &self,
        device: &str,
        grant: &str,
        at: i64,
        output: &str,
        signature: &str,
        now: i64,
    ) -> Result<(), JarvisError> {
        let d = self.devices.authorize(device, now)?;
        if output.len() > MAX_OUTPUT || !secret_spans(output).is_empty() {
            return Err(invalid("a result is small and carries no secret"));
        }
        if !provenance::verify(&d.public_key, &result_message(grant, at, output), signature) {
            return Err(denied("result is not signed by the device"));
        }
        self.store.write(|tx| {
            let g: Option<(String, i64, i64, i64, i64)> = tx
                .query_row(
                    "SELECT device_id, issued_at, expires_at, max_uses, uses FROM dev_grants WHERE id = ?1",
                    [grant],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            Ok(match g {
                None => Err(denied("no such grant")),
                Some((dev, ..)) if dev != device => Err(denied("grant belongs to another device")),
                Some((_, issued, expires, _, _)) if at < issued || at >= expires => {
                    Err(denied("the result was produced outside the grant's time"))
                }
                Some((_, _, _, max, uses)) if uses >= max => Err(JarvisError::new(
                    ErrorCode::ResourceExhausted,
                    "the grant has no uses left",
                )),
                Some(_) => {
                    tx.execute("UPDATE dev_grants SET uses = uses + 1 WHERE id = ?1", [grant])?;
                    tx.execute(
                        "INSERT INTO dev_results(grant_id, at, output, signature) VALUES (?1, ?2, ?3, ?4)",
                        params![grant, at, output, signature],
                    )?;
                    Ok(())
                }
            })
        })?
    }

    pub fn results(&self, grant: &str) -> Result<Vec<Outcome>, JarvisError> {
        self.store.read(|c| {
            let mut st =
                c.prepare("SELECT at, output FROM dev_results WHERE grant_id = ?1 ORDER BY id")?;
            let rows = st
                .query_map([grant], |r| {
                    Ok(Outcome {
                        grant: grant.to_string(),
                        at: r.get(0)?,
                        output: r.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>();
            rows
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op<'a> {
    /// Needs a capability the device itself holds.
    Local(&'a str),
    /// Only the core can do it.
    CoreOnly(&'a str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Core,
    Local,
}

/// What a device may do with an operation right now. Nothing is ever queued for the core.
pub fn route(op: Op<'_>, host_reachable: bool, local: &[&str]) -> Result<Route, JarvisError> {
    match op {
        Op::Local(c) if local.contains(&c) => Ok(Route::Local),
        Op::Local(c) => Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            format!("this device does not have the capability '{c}'"),
        )),
        Op::CoreOnly(_) if host_reachable => Ok(Route::Core),
        Op::CoreOnly(o) => Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            format!("the core host is unreachable: '{o}' runs only on the core and was not queued"),
        )),
    }
}

//! Developer gateway and network discovery (M5 slice S8, REQ-INTEGRATIONS-003). A webhook is
//! authenticated by a per-endpoint HMAC over its timestamp, nonce and body; a nonce is accepted
//! once. Whatever a webhook or a device says is external content: it is returned as untrusted
//! data and nothing here acts on it. Discovery only probes networks the owner approved.

use crate::OWNER;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::keystore::KeyStore;
use jarvis_security::policy::Provenance;
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::net::IpAddr;

/// How far a delivery's timestamp may be from now, either way.
pub const WINDOW_MS: i64 = 300_000;
pub const MAX_BODY: usize = 256 * 1024;
pub const MAX_TARGETS: usize = 1024;
const MIN_SECRET: usize = 16;

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let mut outer = Sha256::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

pub fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter().fold(String::new(), |mut s, x| {
        let _ = write!(s, "{x:02x}");
        s
    })
}

fn mac_input(ts: i64, nonce: &str, body: &[u8]) -> Vec<u8> {
    let mut m = format!("{ts}.{nonce}.").into_bytes();
    m.extend_from_slice(body);
    m
}

/// The signature a sender computes (and the tests use to play the sender).
pub fn sign(secret: &[u8], ts: i64, nonce: &str, body: &[u8]) -> String {
    hex(&hmac_sha256(secret, &mac_input(ts, nonce, body)))
}

fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn plain_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub struct Delivery<'a> {
    pub endpoint: &'a str,
    pub timestamp_ms: i64,
    pub nonce: &'a str,
    pub body: &'a [u8],
    pub signature: &'a str,
}

/// An accepted delivery. The content is data from outside: it can never authorize anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub body: Vec<u8>,
    pub provenance: Provenance,
}

pub struct Webhooks<'a> {
    store: &'a Store,
    keys: &'a dyn KeyStore,
}

fn key_id(id: &str) -> String {
    format!("webhook:{id}")
}

impl<'a> Webhooks<'a> {
    pub fn new(store: &'a Store, keys: &'a dyn KeyStore) -> Self {
        Self { store, keys }
    }

    pub fn register(
        &self,
        id: &str,
        secret: &[u8],
        scopes: &[&str],
        now: i64,
    ) -> Result<(), JarvisError> {
        if !plain_id(id)
            || secret.len() < MIN_SECRET
            || secret.len() > 256
            || scopes.is_empty()
            || scopes
                .iter()
                .any(|s| s.is_empty() || s.contains(',') || s.chars().any(char::is_control))
        {
            return Err(invalid("invalid endpoint id, secret or scopes"));
        }
        self.keys.put(&key_id(id), secret)?;
        self.store.write(|t| {
            t.execute(
                "INSERT INTO webhook_endpoints(id, scopes, state, created_at) VALUES(?1,?2,'ACTIVE',?3)
                 ON CONFLICT(id) DO UPDATE SET scopes=?2, state='ACTIVE'",
                params![id, scopes.join(","), now],
            )
        })?;
        Ok(())
    }

    pub fn rotate(&self, id: &str, secret: &[u8]) -> Result<(), JarvisError> {
        if secret.len() < MIN_SECRET || secret.len() > 256 {
            return Err(invalid("secret is too short"));
        }
        let active: Option<i64> = self.store.read(|c| {
            c.query_row(
                "SELECT 1 FROM webhook_endpoints WHERE id=?1 AND state='ACTIVE'",
                [id],
                |r| r.get(0),
            )
            .optional()
        })?;
        if active.is_none() {
            return Err(invalid("unknown endpoint"));
        }
        self.keys.put(&key_id(id), secret)
    }

    pub fn revoke(&self, id: &str) -> Result<bool, JarvisError> {
        let n = self.store.write(|t| {
            t.execute(
                "UPDATE webhook_endpoints SET state='REVOKED' WHERE id=?1 AND state='ACTIVE'",
                [id],
            )
        })?;
        self.keys.delete(&key_id(id))?;
        Ok(n == 1)
    }

    /// Authenticate a delivery for `scope`. Nothing is recorded unless the signature is valid, so a
    /// forger cannot use up a real sender's nonces.
    pub fn receive(
        &self,
        d: &Delivery<'_>,
        scope: &str,
        now: i64,
    ) -> Result<Received, JarvisError> {
        let row: Option<(String, String)> = self.store.read(|c| {
            c.query_row(
                "SELECT scopes, state FROM webhook_endpoints WHERE id=?1",
                [d.endpoint],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
        })?;
        let Some((scopes, state)) = row else {
            return Err(denied("webhook was not accepted"));
        };
        if state != "ACTIVE" || !scopes.split(',').any(|s| s == scope) {
            return Err(denied("webhook was not accepted"));
        }
        if d.body.len() > MAX_BODY || !plain_id(d.nonce) {
            return Err(invalid("body too large or nonce malformed"));
        }
        if d.timestamp_ms.abs_diff(now) > WINDOW_MS.unsigned_abs() {
            return Err(denied("webhook was not accepted"));
        }
        let secret = self
            .keys
            .get(&key_id(d.endpoint))
            .map_err(|_| denied("webhook was not accepted"))?;
        let want = sign(&secret, d.timestamp_ms, d.nonce, d.body);
        if !ct_eq(want.as_bytes(), d.signature.to_ascii_lowercase().as_bytes()) {
            return Err(denied("webhook was not accepted"));
        }
        let keep_after = now.saturating_sub(2 * WINDOW_MS);
        let fresh = self.store.write(|t| {
            t.execute("DELETE FROM webhook_seen WHERE ts < ?1", [keep_after])?;
            let n = t.execute(
                "INSERT OR IGNORE INTO webhook_seen(endpoint, nonce, ts) VALUES(?1,?2,?3)",
                params![d.endpoint, d.nonce, d.timestamp_ms],
            )?;
            Ok(n == 1)
        })?;
        if !fresh {
            return Err(denied("webhook was not accepted"));
        }
        Ok(Received {
            body: d.body.to_vec(),
            provenance: Provenance::Untrusted,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub ip: IpAddr,
    pub kind: String,
    pub name: String,
}

/// The wire to a network (a recorded fixture in tests).
pub trait Scanner {
    fn probe(&self, ip: IpAddr) -> Option<Device>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub found: Vec<Device>,
    /// Targets outside every approved network: never probed.
    pub skipped: usize,
}

pub struct Networks<'a> {
    store: &'a Store,
}

type Net = (u128, u8, bool);

fn bits(ip: IpAddr) -> (u128, bool) {
    match ip {
        IpAddr::V4(a) => (u128::from(u32::from(a)), false),
        IpAddr::V6(a) => (u128::from(a), true),
    }
}

fn width(v6: bool) -> u8 {
    if v6 {
        128
    } else {
        32
    }
}

fn mask(prefix: u8, v6: bool) -> u128 {
    let w = width(v6);
    if prefix == 0 {
        0
    } else {
        (u128::MAX >> (128 - u32::from(prefix))) << (u32::from(w) - u32::from(prefix))
    }
}

fn in_net(net: Net, ip: IpAddr) -> bool {
    let (b, v6) = bits(ip);
    v6 == net.2 && (b & mask(net.1, v6)) == net.0
}

fn private_blocks() -> [Net; 4] {
    let v4 = |a: [u8; 4], p| (u128::from(u32::from_be_bytes(a)), p, false);
    [
        v4([10, 0, 0, 0], 8),
        v4([172, 16, 0, 0], 12),
        v4([192, 168, 0, 0], 16),
        (u128::from(0xfc00u16) << 112, 7, true),
    ]
}

/// Parse `addr/prefix`; the whole range must lie inside a private block. Returns the canonical text.
fn parse_private(cidr: &str) -> Option<(Net, String)> {
    let (a, p) = cidr.split_once('/')?;
    let ip: IpAddr = a.parse().ok()?;
    let prefix: u8 = p.parse().ok()?;
    let (b, v6) = bits(ip);
    if prefix > width(v6) {
        return None;
    }
    let net: Net = (b & mask(prefix, v6), prefix, v6);
    let inside = private_blocks()
        .iter()
        .any(|blk| blk.2 == v6 && prefix >= blk.1 && (net.0 & mask(blk.1, v6)) == blk.0);
    if !inside {
        return None;
    }
    let canon_ip = if v6 {
        IpAddr::V6(net.0.into())
    } else {
        IpAddr::V4(u32::try_from(net.0).ok()?.into())
    };
    Some((net, format!("{canon_ip}/{prefix}")))
}

fn clean(s: &str, max: usize) -> String {
    let mut out: String = s.chars().filter(|c| !c.is_control()).collect();
    while out.len() > max {
        out.pop();
    }
    out
}

impl<'a> Networks<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    pub fn approve(&self, cidr: &str, label: &str, by: &str, now: i64) -> Result<(), JarvisError> {
        let Some((_, canon)) = parse_private(cidr) else {
            return Err(invalid("only private networks can be approved"));
        };
        if by != OWNER {
            return Err(denied("only the owner approves a network"));
        }
        let label = clean(label, 64);
        self.store.write(|t| {
            t.execute(
                "INSERT INTO gw_networks(cidr, label, approved_by, state, created_at) VALUES(?1,?2,?3,'ACTIVE',?4)
                 ON CONFLICT(cidr) DO UPDATE SET label=?2, approved_by=?3, state='ACTIVE'",
                params![canon, label, by, now],
            )
        })?;
        Ok(())
    }

    /// Revoke a network and forget the devices found on it.
    pub fn revoke(&self, cidr: &str, by: &str) -> Result<bool, JarvisError> {
        if by != OWNER {
            return Err(denied("only the owner revokes a network"));
        }
        let Some((net, canon)) = parse_private(cidr) else {
            return Err(invalid("not a private network"));
        };
        self.store.write(|t| {
            let n = t.execute(
                "UPDATE gw_networks SET state='REVOKED' WHERE cidr=?1 AND state='ACTIVE'",
                [&canon],
            )?;
            let ips: Vec<String> = t
                .prepare("SELECT ip FROM gw_devices")?
                .query_map([], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for ip in ips {
                if ip.parse::<IpAddr>().is_ok_and(|a| in_net(net, a)) {
                    t.execute("DELETE FROM gw_devices WHERE ip=?1", [&ip])?;
                }
            }
            Ok(n == 1)
        })
    }

    fn active(&self) -> Result<Vec<Net>, JarvisError> {
        let rows: Vec<String> = self.store.read(|c| {
            c.prepare("SELECT cidr FROM gw_networks WHERE state='ACTIVE'")?
                .query_map([], |r| r.get(0))?
                .collect()
        })?;
        Ok(rows
            .iter()
            .filter_map(|c| parse_private(c).map(|p| p.0))
            .collect())
    }

    pub fn allowed(&self, ip: IpAddr) -> Result<bool, JarvisError> {
        Ok(self.active()?.into_iter().any(|n| in_net(n, ip)))
    }

    /// Probe the targets that are inside an approved network; count the rest as skipped.
    pub fn discover(
        &self,
        scanner: &dyn Scanner,
        targets: &[IpAddr],
        now: i64,
    ) -> Result<Discovery, JarvisError> {
        if targets.len() > MAX_TARGETS {
            return Err(JarvisError::new(
                ErrorCode::ResourceExhausted,
                "too many targets",
            ));
        }
        let nets = self.active()?;
        let (mut found, mut skipped) = (Vec::new(), 0);
        for &ip in targets {
            if !nets.iter().any(|n| in_net(*n, ip)) {
                skipped += 1;
                continue;
            }
            if let Some(d) = scanner.probe(ip) {
                // The device's own words are untrusted text: stored cleaned and short, never obeyed.
                found.push(Device {
                    ip,
                    kind: clean(&d.kind, 32),
                    name: clean(&d.name, 64),
                });
            }
        }
        self.store.write(|t| {
            for d in &found {
                t.execute(
                    "INSERT INTO gw_devices(ip, kind, name, seen_at) VALUES(?1,?2,?3,?4)
                     ON CONFLICT(ip) DO UPDATE SET kind=?2, name=?3, seen_at=?4",
                    params![d.ip.to_string(), d.kind, d.name, now],
                )?;
            }
            Ok(())
        })?;
        Ok(Discovery { found, skipped })
    }

    pub fn inventory(&self) -> Result<Vec<Device>, JarvisError> {
        let rows: Vec<(String, String, String)> = self.store.read(|c| {
            c.prepare("SELECT ip, kind, name FROM gw_devices ORDER BY ip")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect()
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|(ip, kind, name)| {
                Some(Device {
                    ip: ip.parse().ok()?,
                    kind,
                    name,
                })
            })
            .collect())
    }
}

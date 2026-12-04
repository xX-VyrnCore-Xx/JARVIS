//! The emergency controller and its audit log (REQ-AUTONOMY-003).

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use sha2::{Digest, Sha256};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub trait Stoppable {
    fn name(&self) -> &str;
    fn stop(&self);
}

/// Revokes whatever credentials it can; reports each by name and whether it worked.
pub trait Revoker {
    fn revoke_all(&self) -> Vec<(String, bool)>;
}

#[derive(Debug, Default)]
pub struct Report {
    /// Workers that did not stop in time and were given up on.
    pub forced: Vec<String>,
    pub revoked: Vec<String>,
    pub not_revoked: Vec<String>,
}

pub struct Emergency<'a> {
    store: &'a Store,
}

fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

fn digest(prev: &str, seq: i64, at: i64, actor: &str, event: &str, detail: &str) -> String {
    let mut h = Sha256::new();
    for p in [
        prev,
        &seq.to_string(),
        &at.to_string(),
        actor,
        event,
        detail,
    ] {
        h.update(p.as_bytes());
        h.update([0]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

impl<'a> Emergency<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// Fails while safe mode is on, including after a restart.
    pub fn admit(&self) -> Result<(), JarvisError> {
        let on: i64 = self.store.read(|c| {
            c.query_row("SELECT safe_mode FROM gov_state WHERE id = 1", [], |r| {
                r.get(0)
            })
        })?;
        if on == 1 {
            Err(denied("safe mode: new work is not admitted"))
        } else {
            Ok(())
        }
    }

    fn audit(&self, at: i64, actor: &str, event: &str, detail: &str) -> Result<(), JarvisError> {
        self.store.write(|tx| {
            let (seq, prev): (i64, String) = tx
                .query_row("SELECT seq, hash FROM gov_audit ORDER BY seq DESC LIMIT 1", [], |r| Ok((r.get::<_, i64>(0)? + 1, r.get(1)?)))
                .unwrap_or((1, String::new()));
            let hash = digest(&prev, seq, at, actor, event, detail);
            tx.execute(
                "INSERT INTO gov_audit(seq, at, actor, event, detail, prev_hash, hash) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![seq, at, actor, event, detail, prev, hash],
            )
            .map(|_| ())
        })
    }

    /// Stop admission first (saved before anything else), then stop each worker within `deadline`
    /// and revoke credentials. A worker that does not answer is reported and left behind.
    pub fn trip(
        &self,
        actor: &str,
        reason: &str,
        now: i64,
        workers: &[Arc<dyn Stoppable + Send + Sync>],
        creds: &dyn Revoker,
        deadline: Duration,
    ) -> Result<Report, JarvisError> {
        if actor != "owner" && actor != "watchdog" {
            return Err(denied(
                "only the owner or the watchdog trips the emergency stop",
            ));
        }
        self.store.write(|tx| {
            tx.execute(
                "UPDATE gov_state SET safe_mode = 1, reason = ?1, since = ?2 WHERE id = 1",
                rusqlite::params![reason, now],
            )
            .map(|_| ())
        })?;
        let (tx, rx) = mpsc::channel();
        for (i, w) in workers.iter().enumerate() {
            let (w, tx) = (Arc::clone(w), tx.clone());
            std::thread::spawn(move || {
                w.stop();
                let _ = tx.send(i);
            });
        }
        drop(tx);
        let end = Instant::now() + deadline;
        let mut done = vec![false; workers.len()];
        while done.iter().any(|d| !d) {
            let left = end.saturating_duration_since(Instant::now());
            match rx.recv_timeout(left) {
                Ok(i) => done[i] = true,
                Err(_) => break,
            }
        }
        let mut report = Report::default();
        for (i, w) in workers.iter().enumerate() {
            if !done[i] {
                report.forced.push(w.name().to_string());
            }
        }
        for (name, ok) in creds.revoke_all() {
            if ok {
                report.revoked.push(name)
            } else {
                report.not_revoked.push(name)
            }
        }
        let detail = format!(
            "reason={reason}; forced={}; revoked={}; not_revoked={}",
            report.forced.len(),
            report.revoked.len(),
            report.not_revoked.len()
        );
        self.audit(now, actor, "trip", &detail)?;
        Ok(report)
    }

    /// Only the owner leaves safe mode.
    pub fn resume(&self, actor: &str, now: i64) -> Result<(), JarvisError> {
        if actor != "owner" {
            return Err(denied("only the owner leaves safe mode"));
        }
        self.store.write(|tx| {
            tx.execute(
                "UPDATE gov_state SET safe_mode = 0, reason = NULL, since = NULL WHERE id = 1",
                [],
            )
            .map(|_| ())
        })?;
        self.audit(now, actor, "resume", "")
    }

    /// `Ok(n)` when all `n` entries chain correctly, `Err(seq)` at the first one that does not.
    pub fn verify_audit(&self) -> Result<Result<usize, i64>, JarvisError> {
        let rows: Vec<(i64, i64, String, String, String, String, String)> = self.store.read(|c| {
            let mut st = c.prepare("SELECT seq, at, actor, event, detail, prev_hash, hash FROM gov_audit ORDER BY seq")?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?
                .collect::<rusqlite::Result<_>>();
            v
        })?;
        let mut prev = String::new();
        for (n, (seq, at, actor, event, detail, p, h)) in rows.iter().enumerate() {
            let expect = i64::try_from(n).unwrap_or(0) + 1;
            if *seq != expect || *p != prev || *h != digest(&prev, *seq, *at, actor, event, detail)
            {
                return Ok(Err(*seq));
            }
            prev = h.clone();
        }
        Ok(Ok(rows.len()))
    }
}

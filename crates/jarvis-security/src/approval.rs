//! Single-use approvals bound to the exact action (REQ-SECURITY-002).
//! An approval is tied to the canonical action hash, the actor, a secret nonce (only its hash is
//! stored) and an expiry. Any change to the action, a wrong nonce, expiry or a second use fails.

use crate::action::CanonicalAction;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::{events::publish_in, Store};
use sha2::{Digest, Sha256};

pub struct Approvals<'a>(pub &'a Store);

/// What the owner is shown with a pending approval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    /// Risk class label such as `R3`.
    pub risk: String,
    /// One short sentence: what will happen if the owner says yes.
    pub summary: String,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: String,
    pub action_hash: String,
    pub actor: String,
    pub tool: String,
    pub target: String,
    pub params: std::collections::BTreeMap<String, String>,
    pub risk: String,
    pub summary: String,
    pub task_id: Option<String>,
    pub created_at: i64,
    pub expires_at: i64,
    pub state: String,
}

fn sha(s: &str) -> String {
    Sha256::digest(s.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn ct_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

fn denied(msg: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, msg)
}

fn random_nonce() -> String {
    use std::io::Read;
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .expect("OS entropy source unavailable");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Approvals<'_> {
    /// Create a PENDING approval request for exactly this action.
    pub fn request(
        &self,
        a: &CanonicalAction,
        ttl_ms: i64,
        now_ms: i64,
    ) -> Result<String, JarvisError> {
        self.request_with(
            a,
            ttl_ms,
            now_ms,
            &Context {
                risk: String::new(),
                summary: String::new(),
                task_id: None,
            },
        )
    }

    /// Like [`Approvals::request`], keeping what the owner needs to decide: tool, parameters, risk,
    /// summary and the task it belongs to. A pending approval for the same action (same hash) is
    /// returned instead of creating a second one.
    pub fn request_with(
        &self,
        a: &CanonicalAction,
        ttl_ms: i64,
        now_ms: i64,
        ctx: &Context,
    ) -> Result<String, JarvisError> {
        if ttl_ms <= 0 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "ttl must be positive",
            ));
        }
        let id = jarvis_contracts::new_uuid();
        let hash = a.hash();
        let params = serde_json::to_string(&a.args).map_err(|_| {
            JarvisError::new(ErrorCode::InvalidArgument, "parameters not encodable")
        })?;
        self.0.write(|tx| {
            let existing: Option<String> = tx
                .query_row(
                    "SELECT id FROM approvals WHERE action_hash=?1 AND state='PENDING' AND expires_at > ?2",
                    (&hash, now_ms),
                    |r| r.get(0),
                )
                .ok();
            if let Some(e) = existing {
                return Ok(e);
            }
            tx.execute(
                "INSERT INTO approvals(id, action_hash, expires_at, actor, target, state, created_at, tool, risk, params, summary, task_id) VALUES (?1, ?2, ?3, ?4, ?5, 'PENDING', ?6, ?7, ?8, ?9, ?10, ?11)",
                (&id, &hash, now_ms + ttl_ms, &a.actor, &a.target, now_ms, &a.tool, &ctx.risk, &params, &ctx.summary, &ctx.task_id),
            )?;
            publish_in(tx, &id, "approval.requested", a.tool.as_bytes())?;
            Ok(id)
        })
    }

    fn row(r: &jarvis_store::rusqlite::Row<'_>) -> jarvis_store::rusqlite::Result<Pending> {
        let params: String = r.get(5)?;
        Ok(Pending {
            id: r.get(0)?,
            action_hash: r.get(1)?,
            actor: r.get(2)?,
            tool: r.get(3)?,
            target: r.get(4)?,
            params: serde_json::from_str(&params).unwrap_or_default(),
            risk: r.get(6)?,
            summary: r.get(7)?,
            task_id: r.get(8)?,
            created_at: r.get(9)?,
            expires_at: r.get(10)?,
            state: r.get(11)?,
        })
    }

    const COLS: &'static str = "id, action_hash, actor, tool, target, params, risk, summary, task_id, created_at, expires_at, state";

    /// Approvals the owner can still decide, oldest first.
    pub fn pending(&self, now_ms: i64) -> Result<Vec<Pending>, JarvisError> {
        self.0.read(|c| {
            c.prepare(&format!("SELECT {} FROM approvals WHERE state='PENDING' AND expires_at > ?1 ORDER BY created_at, rowid", Self::COLS))?
                .query_map([now_ms], Self::row)?
                .collect()
        })
    }

    pub fn get(&self, id: &str) -> Result<Option<Pending>, JarvisError> {
        self.0.read(|c| {
            c.query_row(
                &format!("SELECT {} FROM approvals WHERE id=?1", Self::COLS),
                [id],
                Self::row,
            )
            .map(Some)
            .or_else(|e| match e {
                jarvis_store::rusqlite::Error::QueryReturnedNoRows => Ok(None),
                e => Err(e),
            })
        })
    }

    /// The action an approval is bound to, rebuilt from the stored fields; fails if the row no longer
    /// hashes to what was approved (the table was altered).
    pub fn action_of(p: &Pending) -> Result<CanonicalAction, JarvisError> {
        let a = CanonicalAction {
            actor: p.actor.clone(),
            tool: p.tool.clone(),
            target: p.target.clone(),
            args: p.params.clone(),
        };
        if a.hash() != p.action_hash {
            return Err(denied(
                "the stored approval no longer matches its action hash",
            ));
        }
        Ok(a)
    }

    /// Withdraw every pending approval of a task (it was cancelled).
    pub fn deny_for_task(&self, task_id: &str, now_ms: i64) -> Result<usize, JarvisError> {
        self.0.write(|tx| {
            tx.execute(
                "UPDATE approvals SET state='DENIED', decided_at=?2 WHERE task_id=?1 AND state='PENDING'",
                (task_id, now_ms),
            )
        })
    }

    /// Owner decision: grant. Returns the nonce exactly once; only its hash is stored.
    pub fn grant(&self, id: &str, now_ms: i64) -> Result<String, JarvisError> {
        let nonce = random_nonce();
        let ok = self.0.write(|tx| {
            tx.execute(
                "UPDATE approvals SET state='GRANTED', nonce_hash=?2, decided_at=?3 WHERE id=?1 AND state='PENDING' AND expires_at > ?3",
                (id, sha(&nonce), now_ms),
            )
        })?;
        if ok == 1 {
            Ok(nonce)
        } else {
            Err(denied("approval is not pending or has expired"))
        }
    }

    pub fn deny(&self, id: &str, now_ms: i64) -> Result<(), JarvisError> {
        let n = self.0.write(|tx| tx.execute("UPDATE approvals SET state='DENIED', decided_at=?2 WHERE id=?1 AND state='PENDING'", (id, now_ms)))?;
        if n == 1 {
            Ok(())
        } else {
            Err(denied("approval is not pending"))
        }
    }

    /// Atomically verify and use the approval for `action`. Failed checks never consume it.
    pub fn consume(
        &self,
        id: &str,
        nonce: &str,
        action: &CanonicalAction,
        now_ms: i64,
    ) -> Result<(), JarvisError> {
        let verdict: Result<(), &'static str> = self.0.write(|tx| {
            let row: Option<(String, i64, String, String, String)> = tx
                .query_row("SELECT action_hash, expires_at, nonce_hash, state, actor FROM approvals WHERE id=?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .ok();
            let Some((hash, expires, nonce_hash, state, actor)) = row else { return Ok(Err("unknown approval")) };
            if state != "GRANTED" {
                return Ok(Err("approval is not granted or was already used"));
            }
            if now_ms >= expires {
                return Ok(Err("approval expired"));
            }
            if !ct_eq(&sha(nonce), &nonce_hash) {
                return Ok(Err("wrong nonce"));
            }
            if actor != action.actor || !ct_eq(&hash, &action.hash()) {
                return Ok(Err("approval does not match this action"));
            }
            let n = tx.execute("UPDATE approvals SET state='CONSUMED', consumed_at=?2 WHERE id=?1 AND state='GRANTED'", (id, now_ms))?;
            if n != 1 {
                return Ok(Err("approval is not granted or was already used"));
            }
            publish_in(tx, id, "approval.consumed", action.tool.as_bytes())?;
            Ok(Ok(()))
        })?;
        verdict.map_err(denied)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn store(tag: &str) -> Store {
        let d = std::env::temp_dir().join(format!("jsec-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Store::open(&d.join("jarvis.db")).unwrap()
    }

    fn act() -> CanonicalAction {
        CanonicalAction::new(
            "owner",
            "tool.delete",
            "/data/fixture/a",
            &[("mode", "soft")],
        )
    }

    fn granted(s: &Store, now: i64) -> (String, String) {
        let ap = Approvals(s);
        let id = ap.request(&act(), 1_000, now).unwrap();
        let nonce = ap.grant(&id, now).unwrap();
        (id, nonce)
    }

    #[test]
    fn test_security_002_replay_is_rejected() {
        let s = store("replay");
        let (id, nonce) = granted(&s, 100);
        let ap = Approvals(&s);
        ap.consume(&id, &nonce, &act(), 200).unwrap();
        for _ in 0..3 {
            assert_eq!(
                ap.consume(&id, &nonce, &act(), 201).unwrap_err().code,
                ErrorCode::PermissionDenied,
                "a used approval must never work again"
            );
        }
        let n: i64 = s
            .read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM events WHERE kind='approval.consumed'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(n, 1, "one audit event for the single use");
    }

    #[test]
    fn test_security_002_modified_parameters_invalidate_the_approval_without_burning_it() {
        let s = store("modified");
        let (id, nonce) = granted(&s, 100);
        let ap = Approvals(&s);
        let mut variants = vec![
            CanonicalAction::new(
                "owner",
                "tool.delete",
                "/data/fixture/b",
                &[("mode", "soft")],
            ),
            CanonicalAction::new(
                "owner",
                "tool.delete",
                "/data/fixture/a",
                &[("mode", "hard")],
            ),
            CanonicalAction::new(
                "owner",
                "tool.delete",
                "/data/fixture/a",
                &[("mode", "soft"), ("force", "1")],
            ),
            CanonicalAction::new("owner", "tool.wipe", "/data/fixture/a", &[("mode", "soft")]),
            CanonicalAction::new(
                "mallory",
                "tool.delete",
                "/data/fixture/a",
                &[("mode", "soft")],
            ),
        ];
        variants.push(CanonicalAction::new(
            "owner",
            "tool.delete",
            "/data/fixture/a",
            &[],
        ));
        for v in variants {
            assert!(
                ap.consume(&id, &nonce, &v, 200)
                    .unwrap_err()
                    .message
                    .contains("does not match"),
                "{v:?}"
            );
        }
        ap.consume(&id, &nonce, &act(), 200)
            .expect("the exact action still works after failed attempts");
    }

    #[test]
    fn test_security_002_nonce_expiry_and_state_checks() {
        let s = store("checks");
        let ap = Approvals(&s);
        let (id, nonce) = granted(&s, 100);
        assert!(ap
            .consume(&id, "00000000000000000000000000000000", &act(), 200)
            .unwrap_err()
            .message
            .contains("nonce"));
        assert!(ap.consume(&id, "", &act(), 200).is_err());
        assert!(
            ap.consume(&id, &nonce, &act(), 1_100)
                .unwrap_err()
                .message
                .contains("expired"),
            "expiry boundary is exclusive"
        );
        assert!(ap.consume("no-such-id", &nonce, &act(), 200).is_err());
        // Pending (never granted) and denied approvals cannot be consumed.
        let pending = ap.request(&act(), 1_000, 100).unwrap();
        assert!(ap.consume(&pending, &nonce, &act(), 200).is_err());
        let denied = ap.request(&act(), 1_000, 100).unwrap();
        ap.deny(&denied, 150).unwrap();
        assert!(ap.grant(&denied, 160).is_err(), "a denial is final");
        // Granting after expiry is refused.
        let late = ap.request(&act(), 50, 100).unwrap();
        assert!(ap.grant(&late, 200).is_err());
        assert_eq!(
            ap.request(&act(), 0, 100).unwrap_err().code,
            ErrorCode::InvalidArgument
        );
    }

    #[test]
    fn nonce_is_not_stored_in_clear() {
        let s = store("nonce");
        let (id, nonce) = granted(&s, 100);
        let stored: String = s
            .read(|c| {
                c.query_row("SELECT nonce_hash FROM approvals WHERE id=?1", [&id], |r| {
                    r.get(0)
                })
            })
            .unwrap();
        assert_ne!(stored, nonce);
        assert_eq!(stored.len(), 64);
    }

    #[test]
    fn test_security_002_concurrent_consumption_succeeds_exactly_once() {
        let s = Arc::new(store("race"));
        let (id, nonce) = granted(&s, 100);
        let hs: Vec<_> = (0..8)
            .map(|_| {
                let (s, id, nonce) = (s.clone(), id.clone(), nonce.clone());
                std::thread::spawn(move || Approvals(&s).consume(&id, &nonce, &act(), 200).is_ok())
            })
            .collect();
        let wins = hs
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|ok| *ok)
            .count();
        assert_eq!(wins, 1);
    }
}

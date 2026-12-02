//! Durable event bus (REQ-COMMUNICATION-002): transactional outbox, at-least-once delivery,
//! per-aggregate sequence, consumer-side deduplication and bounded exponential retry.
//!
//! Exactly-once *effects* come from running the consumer's effect and its dedup marker in one
//! SQLite transaction. Effects outside the database must be idempotent (use the event id as key).

use crate::{db_err, Store};
use jarvis_contracts::{ErrorCode, JarvisError};
use rusqlite::{OptionalExtension, Transaction};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub aggregate_id: String,
    pub seq: i64,
    pub kind: String,
    pub payload: Vec<u8>,
}

/// A consumer applies an event inside the dedup transaction; `Err` rolls the effect back and retries.
pub trait Consumer {
    fn name(&self) -> &str;
    fn handle(&self, tx: &Transaction<'_>, event: &Event) -> Result<(), String>;
}

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_attempts: i64,
    pub base_ms: i64,
    pub cap_ms: i64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            base_ms: 100,
            cap_ms: 5_000,
        }
    }
}

impl RetryPolicy {
    /// Delay after the `attempts`-th failure (1-based): base * 2^(attempts-1), capped.
    pub fn delay_ms(&self, attempts: i64) -> i64 {
        let shift = u32::try_from((attempts - 1).clamp(0, 30)).unwrap_or(30);
        self.base_ms.saturating_mul(1i64 << shift).min(self.cap_ms)
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub delivered: usize,
    pub failed: usize,
    pub dead: usize,
    pub duplicates_skipped: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    Duplicate,
}

enum Fail {
    Db(rusqlite::Error),
    Handler,
}

impl From<rusqlite::Error> for Fail {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(e)
    }
}

/// Append an event and its outbox row inside the caller's transaction (atomic with other state).
pub fn publish_in(
    tx: &Transaction<'_>,
    aggregate_id: &str,
    kind: &str,
    payload: &[u8],
) -> rusqlite::Result<Event> {
    let seq: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq), 0) + 1 FROM events WHERE aggregate_id = ?1",
        [aggregate_id],
        |r| r.get(0),
    )?;
    let id = jarvis_contracts::new_uuid();
    tx.execute(
        "INSERT INTO events(id, aggregate_id, seq, payload, kind, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        (&id, aggregate_id, seq, payload, kind, jarvis_contracts::now_unix_ms()),
    )?;
    tx.execute("INSERT INTO outbox(event_id) VALUES (?1)", [&id])?;
    Ok(Event {
        id,
        aggregate_id: aggregate_id.into(),
        seq,
        kind: kind.into(),
        payload: payload.into(),
    })
}

fn load(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Event, i64, i64)> {
    Ok((
        Event {
            id: row.get(0)?,
            aggregate_id: row.get(1)?,
            seq: row.get(2)?,
            payload: row.get(3)?,
            kind: row.get(4)?,
        },
        row.get(5)?,
        row.get(6)?,
    ))
}

impl Store {
    pub fn publish(
        &self,
        aggregate_id: &str,
        kind: &str,
        payload: &[u8],
    ) -> Result<Event, JarvisError> {
        if aggregate_id.is_empty() || kind.is_empty() {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "aggregate_id and kind are required",
            ));
        }
        self.write(|tx| publish_in(tx, aggregate_id, kind, payload))
    }

    /// Apply `event` for `consumer` at most once: the effect and the dedup marker commit together.
    pub fn consume_once(
        &self,
        consumer: &dyn Consumer,
        event: &Event,
    ) -> Result<Outcome, JarvisError> {
        match self.consume_inner(consumer, event) {
            Ok(o) => Ok(o),
            Err(Fail::Db(e)) => Err(db_err(&e)),
            Err(Fail::Handler) => Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "consumer failed; will retry",
            )),
        }
    }

    fn consume_inner(&self, consumer: &dyn Consumer, event: &Event) -> Result<Outcome, Fail> {
        self.write_with(|tx| {
            let seen: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM consumed WHERE consumer = ?1 AND event_id = ?2",
                    (consumer.name(), &event.id),
                    |r| r.get(0),
                )
                .optional()?;
            if seen.is_some() {
                return Ok(Outcome::Duplicate);
            }
            consumer.handle(tx, event).map_err(|_| Fail::Handler)?; // detail deliberately dropped (redaction)
            tx.execute(
                "INSERT INTO consumed(consumer, event_id, processed_at) VALUES (?1, ?2, ?3)",
                (consumer.name(), &event.id, jarvis_contracts::now_unix_ms()),
            )?;
            Ok(Outcome::Applied)
        })
    }

    /// Deliver due outbox events to all consumers, oldest first, preserving per-aggregate order.
    /// `now_ms` is injected so retry timing is testable.
    pub fn dispatch(
        &self,
        consumers: &[&dyn Consumer],
        now_ms: i64,
        policy: &RetryPolicy,
        limit: usize,
    ) -> Result<Report, JarvisError> {
        let pending: Vec<(Event, i64, i64)> = self.read(|c| {
            c.prepare(
                "SELECT e.id, e.aggregate_id, e.seq, e.payload, e.kind, o.attempts, o.next_attempt_at
                 FROM outbox o JOIN events e ON e.id = o.event_id
                 WHERE o.delivered_at IS NULL ORDER BY e.rowid LIMIT ?1",
            )?
            .query_map([i64::try_from(limit).unwrap_or(i64::MAX)], load)?
            .collect()
        })?;
        let mut report = Report::default();
        let mut blocked: Vec<String> = Vec::new();
        for (ev, attempts, next_at) in pending {
            if blocked.contains(&ev.aggregate_id) {
                continue; // an earlier event of this aggregate is waiting, failing or dead
            }
            if attempts >= policy.max_attempts {
                blocked.push(ev.aggregate_id.clone());
                continue;
            }
            if next_at > now_ms {
                blocked.push(ev.aggregate_id.clone());
                continue;
            }
            let mut ok = true;
            for c in consumers {
                match self.consume_once(*c, &ev) {
                    Ok(Outcome::Applied) => {}
                    Ok(Outcome::Duplicate) => report.duplicates_skipped += 1,
                    Err(_) => ok = false,
                }
            }
            if ok {
                self.write(|tx| {
                    tx.execute(
                        "UPDATE outbox SET delivered_at = ?2 WHERE event_id = ?1",
                        (&ev.id, now_ms),
                    )
                })?;
                report.delivered += 1;
            } else {
                let n = attempts + 1;
                self.write(|tx| {
                    tx.execute(
                        "UPDATE outbox SET attempts = ?2, next_attempt_at = ?3 WHERE event_id = ?1",
                        (&ev.id, n, now_ms + policy.delay_ms(n)),
                    )
                })?;
                report.failed += 1;
                if n >= policy.max_attempts {
                    report.dead += 1;
                }
                blocked.push(ev.aggregate_id.clone());
            }
        }
        Ok(report)
    }

    /// Events that exhausted their retries (kept, never dropped silently).
    pub fn dead_letters(&self, policy: &RetryPolicy) -> Result<Vec<String>, JarvisError> {
        self.read(|c| {
            c.prepare("SELECT event_id FROM outbox WHERE delivered_at IS NULL AND attempts >= ?1 ORDER BY event_id")?
                .query_map([policy.max_attempts], |r| r.get(0))?
                .collect()
        })
    }

    /// Operator action: give a dead-lettered event a fresh set of attempts.
    pub fn revive(&self, event_id: &str) -> Result<bool, JarvisError> {
        Ok(self.write(|tx| tx.execute("UPDATE outbox SET attempts = 0, next_attempt_at = 0 WHERE event_id = ?1 AND delivered_at IS NULL", [event_id]))? > 0)
    }

    /// Replay: mark an already delivered event pending again. Consumers' dedup absorbs the repeat.
    pub fn replay(&self, event_id: &str) -> Result<bool, JarvisError> {
        Ok(self.write(|tx| tx.execute("UPDATE outbox SET delivered_at = NULL, attempts = 0, next_attempt_at = 0 WHERE event_id = ?1", [event_id]))? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::tmpdb;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// Counts effects both in memory and in a table (the table write is atomic with the dedup marker).
    struct Counter {
        name: &'static str,
        calls: AtomicUsize,
        fail_first: AtomicUsize,
    }

    impl Counter {
        fn new(name: &'static str, fail_first: usize) -> Self {
            Self {
                name,
                calls: AtomicUsize::new(0),
                fail_first: AtomicUsize::new(fail_first),
            }
        }
        fn effects(&self, s: &Store) -> i64 {
            s.read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM effects WHERE consumer = ?1",
                    [self.name],
                    |r| r.get(0),
                )
            })
            .unwrap_or(0)
        }
    }

    impl Consumer for Counter {
        fn name(&self) -> &str {
            self.name
        }
        fn handle(&self, tx: &Transaction<'_>, ev: &Event) -> Result<(), String> {
            tx.execute(
                "CREATE TABLE IF NOT EXISTS effects(consumer TEXT, event_id TEXT)",
                [],
            )
            .map_err(|e| e.to_string())?;
            tx.execute("INSERT INTO effects VALUES (?1, ?2)", (self.name, &ev.id))
                .map_err(|e| e.to_string())?;
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.fail_first.load(Ordering::SeqCst) > 0 {
                self.fail_first.fetch_sub(1, Ordering::SeqCst);
                return Err("synthetic failure with secret-ish detail".into()); // must roll the insert back
            }
            Ok(())
        }
    }

    fn setup(tag: &str) -> Store {
        Store::open(&tmpdb(tag)).unwrap()
    }

    #[test]
    fn test_communication_002_sequences_are_contiguous_per_aggregate_under_concurrency() {
        let s = Arc::new(setup("ev-seq"));
        let hs: Vec<_> = (0..4)
            .map(|t| {
                let s = s.clone();
                std::thread::spawn(move || {
                    for i in 0..25 {
                        s.publish("agg-a", "tick", format!("{t}-{i}").as_bytes())
                            .unwrap();
                        if i % 5 == 0 {
                            s.publish("agg-b", "tick", b"x").unwrap();
                        }
                    }
                })
            })
            .collect();
        hs.into_iter().for_each(|h| h.join().unwrap());
        let seqs: Vec<i64> = s
            .read(|c| {
                c.prepare("SELECT seq FROM events WHERE aggregate_id='agg-a' ORDER BY seq")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap();
        assert_eq!(seqs, (1..=100).collect::<Vec<i64>>());
        let b: i64 = s
            .read(|c| {
                c.query_row(
                    "SELECT MAX(seq) FROM events WHERE aggregate_id='agg-b'",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(b, 20);
        let orphans: i64 = s.read(|c| c.query_row("SELECT COUNT(*) FROM events e LEFT JOIN outbox o ON o.event_id=e.id WHERE o.event_id IS NULL", [], |r| r.get(0))).unwrap();
        assert_eq!(orphans, 0, "every event has an outbox row");
    }

    #[test]
    fn test_communication_002_publish_is_atomic_with_caller_state() {
        let s = setup("ev-atomic");
        let sess = s.create_session("owner").unwrap();
        let r: Result<(), _> = s.write(|tx| {
            publish_in(tx, "task-1", "created", b"")?;
            tx.execute("INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES ('t', 'missing', 'Q', 1, 1)", [])?;
            Ok(())
        });
        assert!(r.is_err());
        let n: i64 = s
            .read(|c| c.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(n, 0, "event must not exist without its state change");
        s.write(|tx| {
            publish_in(tx, "task-1", "created", b"")?;
            tx.execute("INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES ('t', ?1, 'Q', 1, 1)", [&sess])
        })
        .unwrap();
        assert_eq!(
            s.read(|c| c.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0)))
                .unwrap_or(0),
            1
        );
    }

    #[test]
    fn test_communication_002_replayed_duplicate_event_has_effect_once() {
        let s = setup("ev-dup");
        let c = Counter::new("projector", 0);
        let ev = s.publish("agg", "created", b"p").unwrap();
        let p = RetryPolicy::default();
        let r = s.dispatch(&[&c], 1000, &p, 100).unwrap();
        assert_eq!((r.delivered, r.duplicates_skipped), (1, 0));
        assert_eq!((c.calls.load(Ordering::SeqCst), c.effects(&s)), (1, 1));
        // Replay the same event twice: delivered again, consumer effect must not repeat.
        for _ in 0..2 {
            assert!(s.replay(&ev.id).unwrap());
            let r = s.dispatch(&[&c], 2000, &p, 100).unwrap();
            assert_eq!((r.delivered, r.duplicates_skipped), (1, 1));
        }
        assert_eq!(
            (c.calls.load(Ordering::SeqCst), c.effects(&s)),
            (1, 1),
            "effect occurred once"
        );
        // Direct duplicate delivery of the same event object (e.g. from a retrying relay).
        assert_eq!(s.consume_once(&c, &ev).unwrap(), Outcome::Duplicate);
    }

    #[test]
    fn test_communication_002_crash_between_effect_and_ack_is_absorbed() {
        // At-least-once: the effect committed but the outbox was never marked delivered (crash).
        let s = setup("ev-crash");
        let c = Counter::new("projector", 0);
        let ev = s.publish("agg", "created", b"").unwrap();
        assert_eq!(s.consume_once(&c, &ev).unwrap(), Outcome::Applied);
        let pending: i64 = s
            .read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM outbox WHERE delivered_at IS NULL",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(pending, 1);
        let r = s.dispatch(&[&c], 10, &RetryPolicy::default(), 10).unwrap(); // "restart"
        assert_eq!((r.delivered, r.duplicates_skipped), (1, 1));
        assert_eq!(c.effects(&s), 1);
    }

    #[test]
    fn test_communication_002_failure_rolls_back_effect_and_retries_with_backoff() {
        let s = setup("ev-retry");
        let c = Counter::new("projector", 2);
        s.publish("agg", "created", b"").unwrap();
        let p = RetryPolicy {
            max_attempts: 5,
            base_ms: 100,
            cap_ms: 5_000,
        };
        let r = s.dispatch(&[&c], 1_000, &p, 10).unwrap();
        assert_eq!((r.delivered, r.failed), (0, 1));
        assert_eq!(c.effects(&s), 0, "failed attempt's effect rolled back");
        // Not due yet: no attempt at +50ms (delay is 100ms after first failure).
        let r = s.dispatch(&[&c], 1_050, &p, 10).unwrap();
        assert_eq!(
            (r.delivered, r.failed, c.calls.load(Ordering::SeqCst)),
            (0, 0, 1)
        );
        let r = s.dispatch(&[&c], 1_100, &p, 10).unwrap(); // second failure, delay now 200ms
        assert_eq!(r.failed, 1);
        let r = s.dispatch(&[&c], 1_250, &p, 10).unwrap();
        assert_eq!(r.failed + r.delivered, 0, "backoff doubled");
        let r = s.dispatch(&[&c], 1_300, &p, 10).unwrap();
        assert_eq!(r.delivered, 1);
        assert_eq!((c.effects(&s), c.calls.load(Ordering::SeqCst)), (1, 3));
    }

    #[test]
    fn test_communication_002_retry_is_bounded_and_dead_letters_block_only_their_aggregate() {
        let s = setup("ev-dead");
        let bad = Counter::new("projector", usize::MAX / 2);
        let p = RetryPolicy {
            max_attempts: 3,
            base_ms: 10,
            cap_ms: 100,
        };
        let first = s.publish("agg-x", "one", b"").unwrap();
        s.publish("agg-x", "two", b"").unwrap();
        // agg-y is handled by the same consumer type, but will never fail: use a second consumer name.
        let good = Counter::new("projector", 0);
        let mut now = 0;
        for _ in 0..10 {
            now += 1_000;
            s.dispatch(&[&bad], now, &p, 10).unwrap();
        }
        assert_eq!(
            bad.calls.load(Ordering::SeqCst),
            3,
            "exactly max_attempts tries, then no more"
        );
        assert_eq!(s.dead_letters(&p).unwrap(), vec![first.id.clone()]);
        let y = s.publish("agg-y", "one", b"").unwrap();
        let r = s.dispatch(&[&good], now + 1_000, &p, 10).unwrap();
        assert_eq!(r.delivered, 1, "other aggregates unaffected");
        assert!(s
            .read(|c| c.query_row(
                "SELECT delivered_at IS NOT NULL FROM outbox WHERE event_id=?1",
                [&y.id],
                |r| r.get::<_, bool>(0)
            ))
            .unwrap());
        // agg-x event two stayed undelivered behind the dead letter (ordering preserved).
        let undelivered: i64 = s
            .read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM outbox WHERE delivered_at IS NULL",
                    [],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(undelivered, 2);
        // Operator revives; both events then deliver in order.
        assert!(s.revive(&first.id).unwrap());
        for _ in 0..2 {
            now += 1_000;
            s.dispatch(&[&good], now, &p, 10).unwrap();
        }
        let order: Vec<i64> = s
            .read(|c| c.prepare("SELECT e.seq FROM outbox o JOIN events e ON e.id=o.event_id WHERE e.aggregate_id='agg-x' AND o.delivered_at IS NOT NULL ORDER BY o.delivered_at, e.seq")?.query_map([], |r| r.get(0))?.collect())
            .unwrap();
        assert_eq!(order, vec![1, 2]);
    }

    #[test]
    fn test_communication_002_partial_failure_does_not_reapply_to_successful_consumer() {
        let s = setup("ev-multi");
        let a = Counter::new("a", 0);
        let b = Counter::new("b", 1);
        s.publish("agg", "created", b"").unwrap();
        let p = RetryPolicy::default();
        assert_eq!(s.dispatch(&[&a, &b], 0, &p, 10).unwrap().failed, 1);
        assert_eq!(s.dispatch(&[&a, &b], 10_000, &p, 10).unwrap().delivered, 1);
        assert_eq!((a.effects(&s), b.effects(&s)), (1, 1));
        assert_eq!(
            a.calls.load(Ordering::SeqCst),
            1,
            "consumer a saw the event once despite redelivery"
        );
    }

    #[test]
    fn publish_validates_input_and_backoff_is_capped() {
        let s = setup("ev-val");
        assert_eq!(
            s.publish("", "k", b"").unwrap_err().code,
            ErrorCode::InvalidArgument
        );
        let p = RetryPolicy {
            max_attempts: 50,
            base_ms: 100,
            cap_ms: 5_000,
        };
        assert_eq!(
            (p.delay_ms(1), p.delay_ms(2), p.delay_ms(3)),
            (100, 200, 400)
        );
        assert_eq!(p.delay_ms(40), 5_000);
    }
}

/// One entry of the global event log, in the order it was committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEvent {
    pub gseq: i64,
    pub aggregate_id: String,
    pub seq: i64,
    pub kind: String,
    pub payload: Vec<u8>,
    pub created_at: i64,
}

impl Store {
    /// Position of the newest event (0 when the log is empty).
    pub fn log_head(&self) -> Result<i64, JarvisError> {
        self.read(|c| {
            c.query_row("SELECT COALESCE(MAX(gseq), 0) FROM events", [], |r| {
                r.get(0)
            })
        })
    }

    /// Up to `limit` events with a position greater than `cursor`, oldest first.
    pub fn log_after(&self, cursor: i64, limit: usize) -> Result<Vec<LogEvent>, JarvisError> {
        self.read(|c| {
            c.prepare("SELECT gseq, aggregate_id, seq, kind, payload, created_at FROM events WHERE gseq > ?1 ORDER BY gseq LIMIT ?2")?
                .query_map((cursor, i64::try_from(limit).unwrap_or(i64::MAX)), |r| {
                    Ok(LogEvent {
                        gseq: r.get(0)?,
                        aggregate_id: r.get(1)?,
                        seq: r.get(2)?,
                        kind: r.get(3)?,
                        payload: r.get(4)?,
                        created_at: r.get(5)?,
                    })
                })?
                .collect()
        })
    }
}

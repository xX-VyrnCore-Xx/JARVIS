//! The parts of the local API that let any client (a UI, a script) rebuild its view from the core
//! alone and recover after a disconnect: a consistent snapshot, event streams with cursors, and
//! request de-duplication that survives restarts (REQ-COMMUNICATION-003, REQ-UX-001).

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_ipc::Request;
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};

const BATCH: usize = 100;
const HEARTBEAT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(30);
/// How long a recorded response is kept for replays.
const KEEP_MS: i64 = 24 * 3_600_000;

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Run an effectful request at most once per `(actor, idempotency_key)`. A repeat of the same request
/// returns the recorded answer without running it again, also after a restart; the same key with a
/// different method or payload is refused; a repeat while the first is still running is told to
/// retry. Failures are not recorded, so a failed request can be retried with the same key.
pub fn once(
    core: &Core,
    r: &Request,
    run: impl FnOnce() -> Result<Vec<u8>, JarvisError>,
) -> Result<Vec<u8>, JarvisError> {
    let hash = hex(&Sha256::digest(
        [r.method.as_bytes(), b"\0", &r.payload].concat(),
    ));
    let now = jarvis_contracts::now_unix_ms();
    enum Seen {
        Fresh,
        Done(Vec<u8>),
        Running,
        Different,
    }
    let seen = core.store().write(|tx| {
        tx.execute(
            "DELETE FROM api_idempotency WHERE created_at < ?1",
            [now - KEEP_MS],
        )?;
        let row: Option<(String, Option<Vec<u8>>)> = tx
            .query_row(
                "SELECT req_hash, response FROM api_idempotency WHERE actor=?1 AND key=?2",
                (&r.actor_id, &r.idempotency_key),
                |x| Ok((x.get(0)?, x.get(1)?)),
            )
            .ok();
        Ok(match row {
            None => {
                tx.execute(
                    "INSERT INTO api_idempotency(actor, key, method, req_hash, response, created_at) VALUES (?1, ?2, ?3, ?4, NULL, ?5)",
                    (&r.actor_id, &r.idempotency_key, &r.method, &hash, now),
                )?;
                Seen::Fresh
            }
            Some((h, _)) if h != hash => Seen::Different,
            Some((_, Some(resp))) => Seen::Done(resp),
            Some((_, None)) => Seen::Running,
        })
    })?;
    match seen {
        Seen::Done(resp) => Ok(resp),
        Seen::Different => Err(bad(
            "idempotency key was already used for a different request",
        )),
        Seen::Running => Err(JarvisError::new(
            ErrorCode::ResourceExhausted,
            "an identical request is still running; retry shortly",
        )),
        Seen::Fresh => {
            let out = run();
            let _ = core.store().write(|tx| match &out {
                Ok(resp) => tx.execute(
                    "UPDATE api_idempotency SET response=?3 WHERE actor=?1 AND key=?2",
                    (&r.actor_id, &r.idempotency_key, resp),
                ),
                Err(_) => tx.execute(
                    "DELETE FROM api_idempotency WHERE actor=?1 AND key=?2 AND response IS NULL",
                    (&r.actor_id, &r.idempotency_key),
                ),
            });
            out
        }
    }
}

fn event_json(e: &jarvis_store::events::LogEvent) -> serde_json::Value {
    serde_json::json!({
        "gseq": e.gseq,
        "aggregate": e.aggregate_id,
        "seq": e.seq,
        "kind": e.kind,
        // Payloads are text the core itself wrote; anything else is shown with replacement characters.
        "payload": String::from_utf8_lossy(&e.payload),
        "at": e.created_at,
    })
}

/// `events.subscribe`: payload is the cursor (text, the `gseq` of the last event the client has;
/// empty or `0` for the beginning). Every event after it is delivered once, in order, in frames of up
/// to 100; idle streams send an empty frame every two seconds. A cursor ahead of the log is refused:
/// the client belongs to another database or lost its state and must take a new snapshot.
pub fn stream_events(
    core: &Core,
    r: &Request,
    emit: &mut dyn FnMut(Vec<u8>) -> bool,
    stop: &dyn Fn() -> bool,
) -> Result<(), JarvisError> {
    let text = String::from_utf8(r.payload.clone()).map_err(|_| bad("cursor must be UTF-8"))?;
    let mut cursor: i64 = if text.trim().is_empty() {
        0
    } else {
        text.trim()
            .parse()
            .map_err(|_| bad("cursor must be a number"))?
    };
    if cursor < 0 || cursor > core.store().log_head()? {
        return Err(bad("cursor is ahead of the event log: take a new snapshot"));
    }
    let mut last_sent = Instant::now();
    while !stop() {
        let events = core.store().log_after(cursor, BATCH)?;
        if let Some(last) = events.last() {
            cursor = last.gseq;
            let frame = serde_json::json!({"cursor": cursor, "events": events.iter().map(event_json).collect::<Vec<_>>()});
            if !emit(frame.to_string().into_bytes()) {
                return Ok(());
            }
            last_sent = Instant::now();
            continue; // more may be waiting
        }
        if last_sent.elapsed() >= HEARTBEAT {
            let frame = serde_json::json!({"cursor": cursor, "events": []});
            if !emit(frame.to_string().into_bytes()) {
                return Ok(());
            }
            last_sent = Instant::now();
        }
        std::thread::sleep(POLL);
    }
    Ok(())
}

/// What the host is doing, as the throttling governor sees it: enough for a client to lower its own
/// load (the avatar renders less) without knowing how the signals are read.
pub fn host(core: &Core) -> serde_json::Value {
    let h = core.health();
    let (pressure, thermal, swap) =
        h.signals
            .as_ref()
            .map_or(("Unknown".to_string(), "Unknown".to_string(), 0), |s| {
                (
                    format!("{:?}", s.pressure),
                    format!("{:?}", s.thermal),
                    s.swap_used_mib,
                )
            });
    // Readings the dashboard shows as percentages; null when this Mac could not give one.
    let ram = h
        .signals
        .as_ref()
        .and_then(|s| s.mem_available_percent)
        .map(|a| 100u8.saturating_sub(a.min(100)));
    let load = current_load();
    serde_json::json!({
        "level": h.level.as_str(), "pressure": pressure, "thermal": thermal, "swap_used_mib": swap,
        "cpu_percent": load.cpu_percent, "ram_used_percent": ram,
        "ssd_used_percent": load.ssd_used_percent, "gpu_percent": load.gpu_percent,
    })
}

/// The latest processor, disk and graphics readings. Taking them costs about a second of `top`, so one
/// background thread refreshes them every 5 s, and only while a window has asked in the last 30 s: with no
/// window open the core does no measuring at all.
fn current_load() -> jarvis_host::Load {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    static LOAD: OnceLock<Arc<Mutex<jarvis_host::Load>>> = OnceLock::new();
    static ASKED: AtomicU64 = AtomicU64::new(0);
    const IDLE_AFTER_MS: u64 = 30_000;
    let now = || u64::try_from(jarvis_contracts::now_unix_ms()).unwrap_or(0);
    ASKED.store(now(), Ordering::Relaxed);
    let cell = LOAD.get_or_init(|| {
        let cell = Arc::new(Mutex::new(jarvis_host::Load::default()));
        let writer = cell.clone();
        std::thread::Builder::new()
            .name("jarvis-load".into())
            .spawn(move || loop {
                if now().saturating_sub(ASKED.load(Ordering::Relaxed)) < IDLE_AFTER_MS {
                    let l = jarvis_host::read_load();
                    *writer
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = l;
                }
                std::thread::sleep(Duration::from_secs(5));
            })
            .ok();
        cell
    });
    *cell
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Everything a client needs to draw the current state, read in one transaction so that `cursor`
/// is exactly the log position of what is shown: streaming from it neither misses nor repeats an event.
pub fn snapshot(core: &Core) -> Result<String, JarvisError> {
    snapshot_with(core, &|| {})
}

/// [`snapshot`] with a hook that runs between reading the cursor and reading the rest, so a test can
/// commit a change at the worst possible moment.
pub fn snapshot_with(core: &Core, between: &dyn Fn()) -> Result<String, JarvisError> {
    let now = jarvis_contracts::now_unix_ms();
    let body = core.store().read(|c| {
        let tx = c.unchecked_transaction()?;
        let cursor: i64 = tx.query_row("SELECT COALESCE(MAX(gseq), 0) FROM events", [], |r| r.get(0))?;
        between();
        let tasks: Vec<serde_json::Value> = tx
            .prepare("SELECT id, state, priority, origin, deadline FROM tasks ORDER BY rowid DESC LIMIT 100")?
            .query_map([], |r| {
                Ok(serde_json::json!({"id": r.get::<_, String>(0)?, "state": r.get::<_, String>(1)?, "priority": r.get::<_, String>(2)?, "origin": r.get::<_, String>(3)?, "deadline": r.get::<_, i64>(4)?}))
            })?
            .collect::<Result<_, _>>()?;
        let approvals: Vec<serde_json::Value> = tx
            .prepare("SELECT id, action_hash, target, actor, expires_at, tool, risk, summary, params, task_id FROM approvals WHERE state='PENDING' AND expires_at > ?1 ORDER BY created_at, rowid")?
            .query_map([now], |r| {
                Ok(serde_json::json!({"id": r.get::<_, String>(0)?, "action_hash": r.get::<_, String>(1)?, "target": r.get::<_, String>(2)?, "actor": r.get::<_, String>(3)?, "expires_at": r.get::<_, i64>(4)?, "tool": r.get::<_, String>(5)?, "risk": r.get::<_, String>(6)?, "summary": r.get::<_, String>(7)?, "params": serde_json::from_str::<serde_json::Value>(&r.get::<_, String>(8)?).unwrap_or_default(), "task_id": r.get::<_, Option<String>>(9)?}))
            })?
            .collect::<Result<_, _>>()?;
        let incidents: Vec<serde_json::Value> = tx
            .prepare("SELECT id, kind, detail, created_at FROM incidents WHERE resolved_at IS NULL ORDER BY created_at")?
            .query_map([], |r| {
                Ok(serde_json::json!({"id": r.get::<_, String>(0)?, "kind": r.get::<_, String>(1)?, "detail": r.get::<_, String>(2)?, "at": r.get::<_, i64>(3)?}))
            })?
            .collect::<Result<_, _>>()?;
        let reconciliations: Vec<serde_json::Value> = tx
            .prepare("SELECT id, task_id, reason FROM reconciliations WHERE state='OPEN' ORDER BY created_at")?
            .query_map([], |r| {
                Ok(serde_json::json!({"id": r.get::<_, String>(0)?, "task_id": r.get::<_, String>(1)?, "reason": r.get::<_, String>(2)?}))
            })?
            .collect::<Result<_, _>>()?;
        let policy: i64 = tx.query_row("SELECT enabled FROM proactive_policy WHERE id=1", [], |r| r.get(0))?;
        Ok((cursor, tasks, approvals, incidents, reconciliations, policy))
    })?;
    let h = core.health();
    Ok(serde_json::json!({
        "capture": core.capture_state()?,
        "speech": {"speaking": core.speaking(), "thinking": core.thinking()},
        "cursor": body.0,
        "state": core.state().as_str(),
        "host": host(core),
        "health": {"worker_pid": h.worker_pid, "restarts": h.restarts, "inflight": h.inflight, "quarantined": h.quarantined},
        "proactive_enabled": body.5 == 1 && core.proactive_enabled(),
        "tasks": body.1,
        "approvals": body.2,
        "incidents": body.3,
        "reconciliations": body.4,
    })
    .to_string())
}

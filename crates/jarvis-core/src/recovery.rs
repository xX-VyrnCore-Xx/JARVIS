//! State recovery, reconciliation, incidents and restore (REQ-SYSTEM-CORE-002, REQ-RECOVERY-001/002).
//!
//! Rule: nothing that may have had an external effect is replayed blindly. A task that was
//! interrupted with a recorded effect *intent* but no recorded *result* is ambiguous; it is parked
//! as NEEDS_RECONCILIATION until the owner decides. Everything else is safe to replay because
//! completed effects are deduplicated by their durable `effect_log` record.

use crate::actor::{Priority, Task};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::crypto;
use jarvis_privacy::keystore::KeyStore;
use jarvis_store::rusqlite::{self, OptionalExtension, Transaction};
use jarvis_store::{events::publish_in, Store};
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn sha_hex(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn checkpoint(tx: &Transaction<'_>, task_id: &str, label: &str) -> rusqlite::Result<()> {
    tx.execute(
        "INSERT INTO checkpoints(task_id, label, created_at) VALUES (?1, ?2, ?3)",
        (task_id, label, jarvis_contracts::now_unix_ms()),
    )?;
    Ok(())
}

/// A stored task as it must run again: original payload (kept in its `task.queued` event) and priority.
fn load_task(tx: &Transaction<'_>, id: String) -> rusqlite::Result<Task> {
    let payload = payload_of(tx, &id)?;
    let (p, deadline_ms): (String, i64) = tx.query_row(
        "SELECT priority, deadline FROM tasks WHERE id=?1",
        [&id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(Task {
        id,
        payload,
        priority: Priority::parse(&p),
        deadline_ms,
    })
}

/// Original payload of a task (kept in its `task.queued` event).
fn payload_of(tx: &Transaction<'_>, id: &str) -> rusqlite::Result<String> {
    let b: Vec<u8> = tx.query_row(
        "SELECT payload FROM events WHERE aggregate_id=?1 AND kind='task.queued'",
        [id],
        |r| r.get(0),
    )?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

pub fn open_reconciliation(
    tx: &Transaction<'_>,
    task_id: &str,
    reason: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE tasks SET state='NEEDS_RECONCILIATION', revision=revision+1 WHERE id=?1",
        [task_id],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO reconciliations(id, task_id, reason, state, created_at) VALUES (?1, ?2, ?3, 'OPEN', ?4)",
        (jarvis_contracts::new_uuid(), task_id, reason, jarvis_contracts::now_unix_ms()),
    )?;
    checkpoint(tx, task_id, "reconciliation:opened")
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub replay: usize,
    pub flagged: usize,
}

/// Run at startup before any dispatch. Returns the tasks that are safe to (re)run, oldest first.
/// States of a task whose worker is (or was) running it. After a restart the worker is gone, so all of
/// them are treated like RUNNING.
pub const LIVE_STATES: &str = "'RUNNING','PAUSE_REQUESTED','PAUSING','PAUSED','RESUME_REQUESTED'";

pub fn reconcile(store: &Store) -> Result<(Vec<Task>, ReconcileReport), JarvisError> {
    store.write(|tx| {
        // The owner asked to stop these and the worker that would have been told is gone.
        let cancelled: Vec<String> = tx
            .prepare("SELECT id FROM tasks WHERE state='CANCEL_REQUESTED'")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in &cancelled {
            tx.execute(
                "UPDATE tasks SET state='CANCELLED', revision=revision+1 WHERE id=?1",
                [id],
            )?;
            publish_in(tx, id, "task.cancelled", b"")?;
            checkpoint(tx, id, "recovered:cancelled")?;
        }
        let rows: Vec<(String, String)> = tx
            .prepare(&format!(
                "SELECT id, state FROM tasks WHERE state IN ('QUEUED',{LIVE_STATES}) ORDER BY rowid"
            ))?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        let (mut tasks, mut rep) = (Vec::new(), ReconcileReport::default());
        for (id, state) in rows {
            if state != "QUEUED" {
                let ambiguous: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM effect_log WHERE task_id=?1 AND status='INTENT'",
                    [&id],
                    |r| r.get(0),
                )?;
                if ambiguous > 0 {
                    open_reconciliation(tx, &id, "effect intent recorded without a result")?;
                    rep.flagged += 1;
                    continue;
                }
                tx.execute(
                    "UPDATE tasks SET state='QUEUED', revision=revision+1 WHERE id=?1",
                    [&id],
                )?;
                checkpoint(tx, &id, "recovered:requeued")?;
            }
            tasks.push(load_task(tx, id)?);
            rep.replay += 1;
        }
        Ok((tasks, rep))
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciliation {
    pub id: String,
    pub task_id: String,
    pub reason: String,
}

pub fn open_reconciliations(store: &Store) -> Result<Vec<Reconciliation>, JarvisError> {
    store.read(|c| {
        c.prepare("SELECT id, task_id, reason FROM reconciliations WHERE state='OPEN' ORDER BY created_at, id")?
            .query_map([], |r| Ok(Reconciliation { id: r.get(0)?, task_id: r.get(1)?, reason: r.get(2)? }))?
            .collect()
    })
}

/// Owner decision for an ambiguous task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    /// The effect did not happen: forget the intent and run the task again.
    Retry,
    /// The effect did happen: record it as completed so replay does not repeat it.
    EffectHappened,
    /// Give up on the task.
    Fail,
}

pub fn resolve(
    store: &Store,
    recon_id: &str,
    how: Resolution,
) -> Result<Option<Task>, JarvisError> {
    store.write(|tx| {
        let task_id: Option<String> = tx.query_row("SELECT task_id FROM reconciliations WHERE id=?1 AND state='OPEN'", [recon_id], |r| r.get(0)).optional()?;
        let Some(task_id) = task_id else { return Ok(None) };
        let now = jarvis_contracts::now_unix_ms();
        let label = format!("{how:?}");
        tx.execute("UPDATE reconciliations SET state='RESOLVED', resolution=?2, resolved_at=?3 WHERE id=?1", (recon_id, &label, now))?;
        let rerun = match how {
            Resolution::Retry => {
                tx.execute("DELETE FROM effect_log WHERE task_id=?1 AND status='INTENT'", [&task_id])?;
                true
            }
            Resolution::EffectHappened => {
                tx.execute("UPDATE effect_log SET status='DONE', result_hash='owner-attested', completed_at=?2 WHERE task_id=?1 AND status='INTENT'", (&task_id, now))?;
                true
            }
            Resolution::Fail => {
                tx.execute("UPDATE tasks SET state='FAILED', revision=revision+1 WHERE id=?1", [&task_id])?;
                false
            }
        };
        checkpoint(tx, &task_id, &format!("reconciliation:resolved:{label}"))?;
        if rerun {
            tx.execute("UPDATE tasks SET state='QUEUED', revision=revision+1 WHERE id=?1", [&task_id])?;
            return Ok(Some(load_task(tx, task_id)?));
        }
        Ok(None)
    })
}

/// Park every not-yet-finished task during an incident (safe mode).
pub fn suspend_pending(store: &Store) -> Result<usize, JarvisError> {
    store.write(|tx| {
        let ids: Vec<String> = tx
            .prepare(&format!(
                "SELECT id FROM tasks WHERE state IN ('QUEUED',{LIVE_STATES})"
            ))?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in &ids {
            tx.execute(
                "UPDATE tasks SET state='SUSPENDED', revision=revision+1 WHERE id=?1",
                [id],
            )?;
            checkpoint(tx, id, "suspended:incident")?;
        }
        Ok(ids.len())
    })
}

pub fn resume_suspended(store: &Store) -> Result<Vec<Task>, JarvisError> {
    store.write(|tx| {
        let ids: Vec<String> = tx
            .prepare("SELECT id FROM tasks WHERE state='SUSPENDED' ORDER BY rowid")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut out = Vec::new();
        for id in ids {
            tx.execute(
                "UPDATE tasks SET state='QUEUED', revision=revision+1 WHERE id=?1",
                [&id],
            )?;
            checkpoint(tx, &id, "resumed")?;
            out.push(load_task(tx, id)?);
        }
        Ok(out)
    })
}

#[derive(Debug, Clone)]
pub struct Incident {
    pub id: String,
    pub kind: String,
    /// Redacted by construction: counts and kinds only, never task payloads.
    pub detail: String,
}

/// Something the owner should know about that is not an incident (an approval is waiting, a task was
/// cancelled). `text` is already free of secrets and short; delivery channels still sanitize it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub kind: String,
    pub text: String,
}

pub trait Notifier: Send + Sync {
    fn channel(&self) -> &str;
    fn notify(&self, incident: &Incident) -> Result<(), String>;
    /// Deliver a notice. Channels that only record incidents ignore it (the durable event and the
    /// snapshot are the other way to see it).
    fn notice(&self, _: &Notice) -> Result<(), String> {
        Ok(())
    }
}

/// Default notifier: the durable `notifications` row is the notification (UI/OS delivery is a later slice).
pub struct LocalNotifier;

impl Notifier for LocalNotifier {
    fn channel(&self) -> &str {
        "local"
    }
    fn notify(&self, _: &Incident) -> Result<(), String> {
        Ok(())
    }
}

/// Record the incident and an `incident.opened` event atomically, then notify the owner.
pub fn open_incident(
    store: &Store,
    notifier: &dyn Notifier,
    kind: &str,
    detail: &str,
) -> Result<Incident, JarvisError> {
    let inc = Incident {
        id: jarvis_contracts::new_uuid(),
        kind: kind.into(),
        detail: detail.into(),
    };
    store.write(|tx| {
        tx.execute(
            "INSERT INTO incidents(id, kind, detail, created_at) VALUES (?1, ?2, ?3, ?4)",
            (&inc.id, kind, detail, jarvis_contracts::now_unix_ms()),
        )?;
        publish_in(tx, &inc.id, "incident.opened", kind.as_bytes())?;
        Ok(())
    })?;
    if notifier.notify(&inc).is_ok() {
        store.write(|tx| {
            tx.execute(
                "INSERT INTO notifications(id, incident_id, channel, created_at) VALUES (?1, ?2, ?3, ?4)",
                (jarvis_contracts::new_uuid(), &inc.id, notifier.channel(), jarvis_contracts::now_unix_ms()),
            )?;
            Ok(())
        })?;
    }
    Ok(inc)
}

// ---- Backup manifest and restore (REQ-RECOVERY-002) ----

const MANIFEST: &str = "MANIFEST";
const DB_FILE: &str = "jarvis.db";

#[derive(Debug, PartialEq, Eq)]
pub struct RestoreReport {
    pub schema_version: u32,
    pub tasks: Vec<(String, i64)>,
    pub reconcile: ReconcileReport,
    pub objects_verified: usize,
}

/// Write `<dir>/jarvis.db` (online backup) plus `MANIFEST` with its hash and schema version.
/// The manifest detects corruption and accidental edits; it is not authenticated (encryption and
/// signing arrive with the privacy slice), so it does not stop an attacker who can edit both files.
pub fn backup_with_manifest(store: &Store, dir: &Path) -> Result<(), JarvisError> {
    std::fs::create_dir_all(dir)
        .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "cannot create backup dir"))?;
    let db = dir.join(DB_FILE);
    store.backup_to(&db)?;
    let bytes = std::fs::read(&db)
        .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "cannot read backup"))?;
    let version: i64 = store.read(|c| {
        c.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
    })?;
    let text = format!(
        "format=1\ncreated_at={}\nschema_version={version}\ndb_bytes={}\ndb_sha256={}\n",
        jarvis_contracts::now_unix_ms(),
        bytes.len(),
        sha_hex(&bytes)
    );
    std::fs::write(dir.join(MANIFEST), text)
        .map_err(|_| JarvisError::new(ErrorCode::InvalidArgument, "cannot write manifest"))
}

fn field<'a>(manifest: &'a str, key: &str) -> Option<&'a str> {
    manifest
        .lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}

/// Restore `backup_dir` into the clean profile directory `profile`. Verifies the file hash, schema,
/// integrity, object hashes and reconciles interrupted tasks. Never touches an existing profile.
pub fn restore(backup_dir: &Path, profile: &Path) -> Result<RestoreReport, JarvisError> {
    let bad = |m: &str| JarvisError::new(ErrorCode::InvalidArgument, m);
    if profile.exists() && std::fs::read_dir(profile).is_ok_and(|mut d| d.next().is_some()) {
        return Err(bad("restore target must be empty or absent"));
    }
    let manifest =
        std::fs::read_to_string(backup_dir.join(MANIFEST)).map_err(|_| bad("manifest missing"))?;
    let bytes =
        std::fs::read(backup_dir.join(DB_FILE)).map_err(|_| bad("backup database missing"))?;
    if field(&manifest, "db_sha256") != Some(sha_hex(&bytes).as_str())
        || field(&manifest, "db_bytes") != Some(bytes.len().to_string().as_str())
    {
        return Err(bad("backup hash mismatch: refusing to restore"));
    }
    let version: u32 = field(&manifest, "schema_version")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| bad("manifest lacks schema_version"))?;
    restore_bytes(&bytes, version, profile)
}

/// Shared tail of both restore paths: schema gate, write into a clean profile, verify, reconcile.
fn restore_bytes(bytes: &[u8], version: u32, profile: &Path) -> Result<RestoreReport, JarvisError> {
    let bad = |m: &str| JarvisError::new(ErrorCode::InvalidArgument, m);
    if version > jarvis_store::migrate::LATEST {
        return Err(bad("backup is from a newer schema than this build"));
    }
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(profile)
        .map_err(|_| bad("cannot create profile"))?;
    let target = profile.join(DB_FILE);
    std::fs::write(&target, bytes).map_err(|_| bad("cannot write profile database"))?;
    let result = (|| {
        let store = Store::open(&target)?; // migrates older backups forward
        if !store.read(jarvis_store::is_consistent)? {
            return Err(bad("restored database failed integrity checks"));
        }
        let corrupt = store.verify_objects()?;
        if !corrupt.is_empty() {
            return Err(bad("restored objects do not match their recorded hashes"));
        }
        let objects_verified: i64 =
            store.read(|c| c.query_row("SELECT COUNT(*) FROM objects", [], |r| r.get(0)))?;
        let (_, reconcile) = reconcile(&store)?;
        let tasks = store.read(|c| {
            c.prepare("SELECT state, COUNT(*) FROM tasks GROUP BY state ORDER BY state")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })?;
        let schema_version = store.read(|c| {
            c.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get::<_, u32>(0)
            })
        })?;
        Ok(RestoreReport {
            schema_version,
            tasks,
            reconcile,
            objects_verified: usize::try_from(objects_verified).unwrap_or(0),
        })
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(profile); // never leave a half-restored profile behind
    }
    result
}

// ---- Encrypted backups (REQ-PRIVACY-002) ----

fn enc_aad(key_id: &str, version: i64) -> Vec<u8> {
    format!("jarvis.backup.v1|{key_id}|{version}").into_bytes()
}

/// Encrypted backup: the whole database (objects included) is sealed with ChaCha20-Poly1305 under a
/// key held in the key store. The key must already exist; it never appears in the backup.
pub fn backup_encrypted(
    store: &Store,
    dir: &Path,
    keys: &dyn KeyStore,
    key_id: &str,
) -> Result<(), JarvisError> {
    let bad = |m: &str| JarvisError::new(ErrorCode::InvalidArgument, m);
    let key = keys.get(key_id)?;
    std::fs::create_dir_all(dir).map_err(|_| bad("cannot create backup dir"))?;
    // The plaintext snapshot exists only briefly, in a private temporary directory.
    use std::os::unix::fs::DirBuilderExt;
    let tmp = std::env::temp_dir().join(format!("jarvis-bk-{}", jarvis_contracts::new_uuid()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&tmp)
        .map_err(|_| bad("cannot create private temp dir"))?;
    let result = (|| {
        let plain = tmp.join(DB_FILE);
        store.backup_to(&plain)?;
        let bytes = std::fs::read(&plain).map_err(|_| bad("cannot read snapshot"))?;
        let version: i64 = store.read(|c| {
            c.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
        })?;
        let blob = crypto::seal(&key, &enc_aad(key_id, version), &bytes)?;
        std::fs::write(dir.join("jarvis.db.enc"), &blob)
            .map_err(|_| bad("cannot write encrypted backup"))?;
        let text = format!(
            "format=2\nenc=chacha20poly1305\nkey_id={key_id}\ncreated_at={}\nschema_version={version}\nct_bytes={}\nct_sha256={}\nplain_sha256={}\n",
            jarvis_contracts::now_unix_ms(),
            blob.len(),
            sha_hex(&blob),
            sha_hex(&bytes)
        );
        std::fs::write(dir.join(MANIFEST), text).map_err(|_| bad("cannot write manifest"))
    })();
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

/// Restore an encrypted backup. Works only with the authorized key: no key, a different key or any
/// modification of the ciphertext or manifest fails before anything is written to the profile.
pub fn restore_encrypted(
    backup_dir: &Path,
    profile: &Path,
    keys: &dyn KeyStore,
) -> Result<RestoreReport, JarvisError> {
    let bad = |m: &str| JarvisError::new(ErrorCode::InvalidArgument, m);
    if profile.exists() && std::fs::read_dir(profile).is_ok_and(|mut d| d.next().is_some()) {
        return Err(bad("restore target must be empty or absent"));
    }
    let manifest =
        std::fs::read_to_string(backup_dir.join(MANIFEST)).map_err(|_| bad("manifest missing"))?;
    if field(&manifest, "enc") != Some("chacha20poly1305") {
        return Err(bad("backup is not encrypted with a supported cipher"));
    }
    let key_id = field(&manifest, "key_id").ok_or_else(|| bad("manifest lacks key_id"))?;
    let version: u32 = field(&manifest, "schema_version")
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| bad("manifest lacks schema_version"))?;
    let blob = std::fs::read(backup_dir.join("jarvis.db.enc"))
        .map_err(|_| bad("encrypted backup missing"))?;
    if field(&manifest, "ct_sha256") != Some(sha_hex(&blob).as_str()) {
        return Err(bad("backup hash mismatch: refusing to restore"));
    }
    let key = keys.get(key_id).map_err(|_| {
        JarvisError::new(
            ErrorCode::PermissionDenied,
            "the backup key is not available",
        )
    })?;
    let bytes = crypto::open(&key, &enc_aad(key_id, i64::from(version)), &blob)?;
    if field(&manifest, "plain_sha256") != Some(sha_hex(&bytes).as_str()) {
        return Err(bad("decrypted backup does not match its manifest"));
    }
    restore_bytes(&bytes, version, profile)
}

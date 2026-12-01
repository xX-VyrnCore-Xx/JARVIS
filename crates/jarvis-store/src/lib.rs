//! Local persistence (REQ-DATA-001/002/003): SQLite WAL, foreign keys, busy timeout, versioned
//! transactional migrations, one coordinated writer, many readers, rebuildable derived index.
//! Timestamps are UTC Unix milliseconds; ids are UUIDv4 text. Objects are stored in-database for
//! now; encryption/protected object files arrive with the privacy slice (S7).

pub mod events;
pub mod index;
pub mod migrate;

use jarvis_contracts::{ErrorCode, JarvisError};
use rusqlite::{Connection, OpenFlags};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

pub use rusqlite;

pub(crate) fn db_err(e: &rusqlite::Error) -> JarvisError {
    // Messages from SQLite may include paths or SQL; keep them out of the typed error.
    let code = match e {
        rusqlite::Error::SqliteFailure(f, _)
            if matches!(
                f.code,
                rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked
            ) =>
        {
            ErrorCode::ResourceExhausted
        }
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            ErrorCode::InvalidArgument
        }
        _ => ErrorCode::InvalidArgument,
    };
    JarvisError::new(
        code,
        format!(
            "storage error: {}",
            e.sqlite_error_code()
                .map_or_else(|| "other".into(), |c| format!("{c:?}"))
        ),
    )
}

const BUSY_TIMEOUT: Duration = Duration::from_millis(5000);

fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    Ok(())
}

/// One writer connection behind a mutex (single coordinated writer) plus on-demand readers.
pub struct Store {
    path: PathBuf,
    writer: Mutex<Connection>,
}

impl Store {
    /// Open (creating if needed), enable WAL and apply all migrations.
    pub fn open(path: &Path) -> Result<Self, JarvisError> {
        let mut conn = Connection::open(path).map_err(|e| db_err(&e))?;
        configure(&conn).map_err(|e| db_err(&e))?;
        let mode: String = conn
            .query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))
            .map_err(|e| db_err(&e))?;
        if !mode.eq_ignore_ascii_case("wal") {
            return Err(JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "WAL journal mode unavailable on this filesystem",
            ));
        }
        migrate::migrate_to(&mut conn, migrate::LATEST)?;
        Ok(Self {
            path: path.into(),
            writer: Mutex::new(conn),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Run `f` inside one IMMEDIATE transaction on the single writer; commit only if `f` is Ok.
    pub fn write<T>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> rusqlite::Result<T>,
    ) -> Result<T, JarvisError> {
        let mut conn = self
            .writer
            .lock()
            .map_err(|_| JarvisError::new(ErrorCode::ResourceExhausted, "writer poisoned"))?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|e| db_err(&e))?;
        let out = f(&tx).map_err(|e| db_err(&e))?;
        tx.commit().map_err(|e| db_err(&e))?;
        Ok(out)
    }

    /// Like [`Store::write`] but lets the closure return its own error type (rolled back on `Err`).
    pub(crate) fn write_with<T, E: From<rusqlite::Error>>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut conn = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    /// Independent read-only connection (WAL readers never block the writer).
    pub fn reader(&self) -> Result<Connection, JarvisError> {
        let c = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| db_err(&e))?;
        configure(&c).map_err(|e| db_err(&e))?;
        Ok(c)
    }

    pub fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> Result<T, JarvisError> {
        f(&self.reader()?).map_err(|e| db_err(&e))
    }

    /// Consistent online snapshot through SQLite's backup API (safe while writers are active).
    pub fn backup_to(&self, dest: &Path) -> Result<(), JarvisError> {
        if dest.exists() {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "backup destination exists",
            ));
        }
        let conn = self
            .writer
            .lock()
            .map_err(|_| JarvisError::new(ErrorCode::ResourceExhausted, "writer poisoned"))?;
        let mut out = Connection::open(dest).map_err(|e| db_err(&e))?;
        {
            let b = rusqlite::backup::Backup::new(&conn, &mut out).map_err(|e| db_err(&e))?;
            b.run_to_completion(256, Duration::from_millis(5), None)
                .map_err(|e| db_err(&e))?;
        }
        Ok(())
    }

    /// Recompute the SHA-256 of every stored object; returns ids whose content no longer matches.
    pub fn verify_objects(&self) -> Result<Vec<String>, JarvisError> {
        use sha2::{Digest, Sha256};
        self.read(|c| {
            let mut bad = Vec::new();
            let mut st = c.prepare("SELECT id, sha256, content FROM objects ORDER BY id")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let (id, want, content): (String, String, Vec<u8>) =
                    (r.get(0)?, r.get(1)?, r.get(2)?);
                let got: String = Sha256::digest(&content)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                if got != want {
                    bad.push(id);
                }
            }
            Ok(bad)
        })
    }

    pub fn create_session(&self, owner: &str) -> Result<String, JarvisError> {
        let id = jarvis_contracts::new_uuid();
        let now = jarvis_contracts::now_unix_ms();
        self.write(|tx| {
            tx.execute(
                "INSERT INTO sessions(id, owner, created_at) VALUES (?1, ?2, ?3)",
                (&id, owner, now),
            )
        })?;
        Ok(id)
    }

    pub fn create_task(&self, session_id: &str, deadline: i64) -> Result<String, JarvisError> {
        let id = jarvis_contracts::new_uuid();
        self.write(|tx| {
            tx.execute(
                "INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES (?1, ?2, 'QUEUED', 1, ?3)",
                (&id, session_id, deadline),
            )
        })?;
        Ok(id)
    }
}

/// `PRAGMA integrity_check` and `foreign_key_check` both clean.
pub fn is_consistent(conn: &Connection) -> rusqlite::Result<bool> {
    let ic: String = conn.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    let fk: i64 = conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
        r.get(0)
    })?;
    Ok(ic == "ok" && fk == 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::sync::Arc;

    pub fn tmpdb(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jstore-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("jarvis.db")
    }

    #[test]
    fn test_data_001_pragmas_wal_fk_busy_timeout() {
        let s = Store::open(&tmpdb("pragma")).unwrap();
        s.write(|tx| {
            let mode: String = tx.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
            assert_eq!(mode, "wal");
            Ok(())
        })
        .unwrap();
        let r = s.reader().unwrap();
        let fk: i64 = r
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        let bt: i64 = r
            .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
            .unwrap();
        assert_eq!((fk, bt), (1, 5000));
    }

    #[test]
    fn test_data_001_foreign_keys_enforced_and_failed_write_rolls_back() {
        let s = Store::open(&tmpdb("fk")).unwrap();
        assert!(s.create_task("no-such-session", 1).is_err());
        let sess = s.create_session("owner").unwrap();
        let r: Result<(), _> = s.write(|tx| {
            tx.execute("INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES ('t1', ?1, 'QUEUED', 1, 1)", [&sess])?;
            tx.execute("INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES ('t2', 'bad', 'QUEUED', 1, 1)", [])?;
            Ok(())
        });
        assert!(r.is_err());
        let n: i64 = s
            .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(n, 0, "partial transaction must not persist");
    }

    #[test]
    fn test_data_001_concurrent_readers_and_writer() {
        let s = Arc::new(Store::open(&tmpdb("conc")).unwrap());
        let sess = s.create_session("owner").unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let seen_max = Arc::new(AtomicI64::new(0));
        let readers: Vec<_> = (0..4)
            .map(|_| {
                let (s, done, seen) = (s.clone(), done.clone(), seen_max.clone());
                std::thread::spawn(move || {
                    let mut last = 0;
                    while !done.load(Ordering::SeqCst) {
                        let n: i64 = s
                            .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)))
                            .expect("reader must not fail or lock");
                        assert!(n >= last, "committed rows must never disappear");
                        last = n;
                        seen.fetch_max(n, Ordering::SeqCst);
                    }
                })
            })
            .collect();
        let writers: Vec<_> = (0..2)
            .map(|_| {
                let (s, sess) = (s.clone(), sess.clone());
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        s.create_task(&sess, 1).unwrap();
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        done.store(true, Ordering::SeqCst);
        for r in readers {
            r.join().unwrap();
        }
        let n: i64 = s
            .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)))
            .unwrap();
        assert_eq!(n, 200);
        assert!(s.read(is_consistent).unwrap());
    }

    /// Child half of the crash test: commits rows forever, printing an ACK after each durable commit.
    #[test]
    fn crash_child() {
        let Ok(path) = std::env::var("JARVIS_STORE_CRASH_DB") else {
            return;
        };
        let s = Store::open(Path::new(&path)).unwrap();
        let sess = s.create_session("owner").unwrap();
        let mut i = 0;
        loop {
            i += 1;
            s.create_task(&sess, i).unwrap();
            println!("ACK {i}");
        }
    }

    #[test]
    fn test_data_001_crash_recovery_preserves_committed_records() {
        let db = tmpdb("crash");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "tests::crash_child",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("JARVIS_STORE_CRASH_DB", &db)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut acked = 0i64;
        for line in BufReader::new(child.stdout.take().unwrap())
            .lines()
            .map_while(Result::ok)
        {
            if let Some(n) = line.strip_prefix("ACK ") {
                acked = n.parse().unwrap();
                if acked >= 150 {
                    break;
                }
            }
        }
        child.kill().unwrap(); // SIGKILL mid-stream: no clean shutdown, WAL left behind
        let _ = child.wait();
        assert!(acked >= 150, "child produced too few commits: {acked}");
        let s = Store::open(&db).unwrap(); // recovery happens on open
        let n: i64 = s
            .read(|c| c.query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0)))
            .unwrap();
        assert!(
            n >= acked,
            "every acknowledged commit must survive: {n} < {acked}"
        );
        assert!(s.read(is_consistent).unwrap());
    }

    #[test]
    fn test_data_002_schema_matches_spec() {
        let s = Store::open(&tmpdb("schema")).unwrap();
        let tables: Vec<String> = s
            .read(|c| {
                c.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%' ORDER BY name")?
                    .query_map([], |r| r.get(0))?
                    .collect()
            })
            .unwrap();
        for t in [
            "sessions",
            "tasks",
            "events",
            "outbox",
            "approvals",
            "memories",
            "edges",
            "objects",
            "derived_index",
            "schema_migrations",
        ] {
            assert!(
                tables.iter().any(|x| x == t),
                "missing table {t}: {tables:?}"
            );
        }
        let v: i64 = s
            .read(|c| {
                c.query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                    r.get(0)
                })
            })
            .unwrap();
        assert_eq!(v, i64::from(migrate::LATEST));
    }
}

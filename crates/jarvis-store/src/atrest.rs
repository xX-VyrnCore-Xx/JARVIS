//! Objects encrypted at rest (REQ-DATA-001). With a cipher installed, object content is sealed with an
//! authenticated cipher before it reaches SQLite, the content hash is keyed (so a stored hash does not
//! confirm a guessed document), and the term index holds blinded terms instead of words. The cipher is
//! a trait so the key handling (Keychain, rotation) lives in `jarvis-privacy`; this crate only knows
//! key ids. Rows written before encryption was enabled have `key_id` NULL and are converted by
//! [`Store::reencrypt_to`].

use crate::index::{index_terms, terms};
use crate::Store;
use jarvis_contracts::{ErrorCode, JarvisError};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub trait ObjectCipher: Send + Sync {
    /// Key used for everything written now.
    fn active(&self) -> String;
    fn seal(&self, key_id: &str, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, JarvisError>;
    /// Fails when the key was retired or never existed, and when the data was altered.
    fn open(&self, key_id: &str, aad: &[u8], blob: &[u8]) -> Result<Vec<u8>, JarvisError>;
    /// Deterministic keyed tag for an index term.
    fn blind(&self, key_id: &str, term: &str) -> Result<String, JarvisError>;
    /// Keyed content hash (hex).
    fn hash(&self, key_id: &str, data: &[u8]) -> Result<String, JarvisError>;
}

fn aad(id: &str, key_id: &str) -> Vec<u8> {
    format!("jarvis-object|{id}|{key_id}").into_bytes()
}

fn hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

fn plain_hash(c: &[u8]) -> String {
    hex(&Sha256::digest(c))
}

fn corrupt(what: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, what)
}

struct Row {
    id: String,
    key_id: Option<String>,
    hash: String,
    content: Vec<u8>,
}

impl Store {
    /// Install the cipher: objects written from now on are encrypted.
    pub fn set_cipher(&self, c: Arc<dyn ObjectCipher>) {
        *self
            .cipher
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(c);
    }

    pub fn cipher(&self) -> Option<Arc<dyn ObjectCipher>> {
        self.cipher
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn index_tags(
        c: Option<(&dyn ObjectCipher, &str)>,
        content: &[u8],
    ) -> Result<Vec<String>, JarvisError> {
        match c {
            None => Ok(terms(content).into_iter().collect()),
            Some((c, k)) => terms(content)
                .into_iter()
                .map(|t| c.blind(k, &t).map(|b| format!("b1:{b}")))
                .collect(),
        }
    }

    /// Store an object and index it in the same transaction. Encrypted when a cipher is installed.
    pub fn put_object(&self, content: &[u8]) -> Result<String, JarvisError> {
        let id = jarvis_contracts::new_uuid();
        let cipher = self.cipher();
        let (key_id, hash, blob, tags) = match &cipher {
            None => (
                None,
                plain_hash(content),
                content.to_vec(),
                Self::index_tags(None, content)?,
            ),
            Some(c) => {
                let k = c.active();
                (
                    Some(k.clone()),
                    c.hash(&k, content)?,
                    c.seal(&k, &aad(&id, &k), content)?,
                    Self::index_tags(Some((c.as_ref(), &k)), content)?,
                )
            }
        };
        self.write(|tx| {
            tx.execute(
                "INSERT INTO objects(id, sha256, size, content, created_at, key_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                (&id, &hash, content.len() as i64, &blob, jarvis_contracts::now_unix_ms(), &key_id),
            )?;
            index_terms(tx, &id, tags)
        })?;
        Ok(id)
    }

    /// The plaintext of an object, or `None` when it does not exist. Fails if it was altered or its
    /// key is no longer available.
    pub fn get_object(&self, id: &str) -> Result<Option<Vec<u8>>, JarvisError> {
        let row = self.read(|c| {
            match c.query_row(
                "SELECT id, key_id, sha256, content FROM objects WHERE id=?1",
                [id],
                |r| {
                    Ok(Row {
                        id: r.get(0)?,
                        key_id: r.get(1)?,
                        hash: r.get(2)?,
                        content: r.get(3)?,
                    })
                },
            ) {
                Ok(r) => Ok(Some(r)),
                Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
                Err(e) => Err(e),
            }
        })?;
        row.map(|r| self.plaintext(&r)).transpose()
    }

    fn plaintext(&self, r: &Row) -> Result<Vec<u8>, JarvisError> {
        match &r.key_id {
            None => Ok(r.content.clone()),
            Some(k) => {
                let c = self
                    .cipher()
                    .ok_or_else(|| corrupt("object is encrypted but no key is available"))?;
                c.open(k, &aad(&r.id, k), &r.content)
            }
        }
    }

    /// Objects containing `term`. With a cipher the active key's tag is searched as well as the
    /// plaintext term, so rows from before encryption was enabled are still found until converted.
    pub fn search(&self, term: &str) -> Result<Vec<String>, JarvisError> {
        let t = term.to_lowercase();
        let tag = match self.cipher() {
            Some(c) => {
                let k = c.active();
                format!("b1:{}", c.blind(&k, &t)?)
            }
            None => t.clone(),
        };
        self.read(|c| {
            c.prepare("SELECT DISTINCT object_id FROM derived_index WHERE term IN (?1, ?2) ORDER BY object_id")?
                .query_map([&t, &tag], |r| r.get(0))?
                .collect()
        })
    }

    /// Drop and recompute the whole index from source objects (ordered by id).
    pub fn rebuild_index(&self) -> Result<(), JarvisError> {
        let rows = self.all_rows()?;
        let cipher = self.cipher();
        let mut work = vec![];
        for r in &rows {
            let pt = self.plaintext(r)?;
            let tags = match (&r.key_id, &cipher) {
                (Some(k), Some(c)) => Self::index_tags(Some((c.as_ref(), k)), &pt)?,
                _ => Self::index_tags(None, &pt)?,
            };
            work.push((r.id.clone(), tags));
        }
        self.write(|tx| {
            tx.execute("DELETE FROM derived_index", [])?;
            for (id, tags) in work {
                index_terms(tx, &id, tags)?;
            }
            Ok(())
        })
    }

    fn all_rows(&self) -> Result<Vec<Row>, JarvisError> {
        self.read(|c| {
            c.prepare("SELECT id, key_id, sha256, content FROM objects ORDER BY id")?
                .query_map([], |r| {
                    Ok(Row {
                        id: r.get(0)?,
                        key_id: r.get(1)?,
                        hash: r.get(2)?,
                        content: r.get(3)?,
                    })
                })?
                .collect()
        })
    }

    /// Recompute the hash of every object; returns ids that no longer match (or cannot be opened).
    pub fn verify_objects(&self) -> Result<Vec<String>, JarvisError> {
        let cipher = self.cipher();
        let mut bad = vec![];
        for r in self.all_rows()? {
            let ok = match (&r.key_id, &cipher) {
                (None, _) => plain_hash(&r.content) == r.hash,
                (Some(k), Some(c)) => c
                    .open(k, &aad(&r.id, k), &r.content)
                    .and_then(|pt| c.hash(k, &pt))
                    .is_ok_and(|h| h == r.hash),
                (Some(_), None) => false,
            };
            if !ok {
                bad.push(r.id);
            }
        }
        Ok(bad)
    }

    /// Re-seal every object that is not yet under `key_id` (plaintext rows included) and re-index
    /// them, all in one transaction: after it returns either every row moved or none did. Safe to
    /// repeat after a crash. Returns the number of rows converted.
    pub fn reencrypt_to(&self, key_id: &str) -> Result<usize, JarvisError> {
        let cipher = self
            .cipher()
            .ok_or_else(|| corrupt("no cipher installed"))?;
        let mut changes = vec![];
        for r in self.all_rows()? {
            if r.key_id.as_deref() == Some(key_id) {
                continue;
            }
            let pt = self.plaintext(&r)?;
            let blob = cipher.seal(key_id, &aad(&r.id, key_id), &pt)?;
            let hash = cipher.hash(key_id, &pt)?;
            let tags = Self::index_tags(Some((cipher.as_ref(), key_id)), &pt)?;
            changes.push((r.id, blob, hash, tags));
        }
        let n = changes.len();
        self.write(|tx| {
            for (id, blob, hash, tags) in changes {
                tx.execute(
                    "UPDATE objects SET content=?2, sha256=?3, key_id=?4 WHERE id=?1",
                    (&id, &blob, &hash, key_id),
                )?;
                tx.execute("DELETE FROM derived_index WHERE object_id=?1", [&id])?;
                index_terms(tx, &id, tags)?;
            }
            Ok(())
        })?;
        if n > 0 {
            self.scrub()?;
        }
        Ok(n)
    }

    /// Remove traces of replaced content: truncate the write-ahead log and rebuild the file, so
    /// superseded plaintext does not survive in free pages or the log.
    pub fn scrub(&self) -> Result<(), JarvisError> {
        let c = self
            .writer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(|e| crate::db_err(&e))
    }

    /// Key ids in use and how many objects use each (`None` = plaintext).
    pub fn key_usage(&self) -> Result<Vec<(Option<String>, i64)>, JarvisError> {
        self.read(|c| {
            c.prepare("SELECT key_id, COUNT(*) FROM objects GROUP BY key_id ORDER BY key_id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect()
        })
    }
}

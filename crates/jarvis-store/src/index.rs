//! Objects and the derived index (REQ-DATA-003). The index is a pure function of the source
//! objects: deleting a source purges its entries, and a rebuild is deterministic. The term index
//! stands in for the embedded vector index, whose library is a pending benchmark decision.

use crate::Store;
use jarvis_contracts::JarvisError;
use rusqlite::Transaction;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub fn terms(content: &[u8]) -> BTreeSet<String> {
    String::from_utf8_lossy(content)
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() > 1)
        .map(str::to_string)
        .collect()
}

fn index_object(tx: &Transaction<'_>, id: &str, content: &[u8]) -> rusqlite::Result<()> {
    for t in terms(content) {
        tx.execute(
            "INSERT INTO derived_index(term, object_id) VALUES (?1, ?2)",
            (t, id),
        )?;
    }
    Ok(())
}

impl Store {
    /// Store an object (hash recorded) and index it in the same transaction.
    pub fn put_object(&self, content: &[u8]) -> Result<String, JarvisError> {
        let id = jarvis_contracts::new_uuid();
        let sha: String = Sha256::digest(content)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        self.write(|tx| {
            tx.execute(
                "INSERT INTO objects(id, sha256, size, content, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                (&id, &sha, content.len() as i64, content, jarvis_contracts::now_unix_ms()),
            )?;
            index_object(tx, &id, content)
        })?;
        Ok(id)
    }

    /// Delete the source; its derived entries go in the same transaction (ON DELETE CASCADE).
    pub fn delete_object(&self, id: &str) -> Result<bool, JarvisError> {
        Ok(self.write(|tx| tx.execute("DELETE FROM objects WHERE id = ?1", [id]))? > 0)
    }

    pub fn search(&self, term: &str) -> Result<Vec<String>, JarvisError> {
        self.read(|c| {
            c.prepare("SELECT object_id FROM derived_index WHERE term = ?1 ORDER BY object_id")?
                .query_map([term.to_lowercase()], |r| r.get(0))?
                .collect()
        })
    }

    /// Drop and recompute the whole index from source objects (ordered by id).
    pub fn rebuild_index(&self) -> Result<(), JarvisError> {
        self.write(|tx| {
            tx.execute("DELETE FROM derived_index", [])?;
            let rows: Vec<(String, Vec<u8>)> = tx
                .prepare("SELECT id, content FROM objects ORDER BY id")?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            for (id, content) in rows {
                index_object(tx, &id, &content)?;
            }
            Ok(())
        })
    }

    /// Order-independent digest of the index contents.
    pub fn index_digest(&self) -> Result<String, JarvisError> {
        self.read(|c| {
            let mut h = Sha256::new();
            let mut st =
                c.prepare("SELECT term, object_id FROM derived_index ORDER BY term, object_id")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                h.update(r.get::<_, String>(0)?.as_bytes());
                h.update(b"|");
                h.update(r.get::<_, String>(1)?.as_bytes());
                h.update(b"\n");
            }
            Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::{tests::tmpdb, Store};

    #[test]
    fn test_data_003_delete_source_purges_index() {
        let s = Store::open(&tmpdb("idx-del")).unwrap();
        let a = s.put_object(b"alpha beta synthetic").unwrap();
        let b = s.put_object(b"beta gamma synthetic").unwrap();
        assert_eq!(s.search("beta").unwrap().len(), 2);
        assert!(s.delete_object(&a).unwrap());
        assert_eq!(s.search("beta").unwrap(), vec![b.clone()]);
        assert!(
            s.search("alpha").unwrap().is_empty(),
            "no trace of deleted source"
        );
        let leftovers: i64 = s
            .read(|c| {
                c.query_row(
                    "SELECT COUNT(*) FROM derived_index WHERE object_id = ?1",
                    [&a],
                    |r| r.get(0),
                )
            })
            .unwrap();
        assert_eq!(leftovers, 0);
        assert!(!s.delete_object(&a).unwrap());
    }

    #[test]
    fn test_data_003_rebuild_is_deterministic_and_repairs_damage() {
        let s = Store::open(&tmpdb("idx-rebuild")).unwrap();
        for t in ["one two three", "two four", "five Six SEVEN two"] {
            s.put_object(t.as_bytes()).unwrap();
        }
        let before = s.index_digest().unwrap();
        s.rebuild_index().unwrap();
        assert_eq!(
            s.index_digest().unwrap(),
            before,
            "rebuild must reproduce the same index"
        );
        s.write(|tx| tx.execute("DELETE FROM derived_index WHERE term = 'two'", []))
            .unwrap();
        assert_ne!(s.index_digest().unwrap(), before);
        s.rebuild_index().unwrap();
        assert_eq!(s.index_digest().unwrap(), before);
        assert_eq!(s.search("SIX").unwrap().len(), 1);
    }

    #[test]
    fn object_hash_and_size_recorded() {
        let s = Store::open(&tmpdb("idx-hash")).unwrap();
        let id = s.put_object(b"abc").unwrap();
        let (sha, size): (String, i64) = s
            .read(|c| {
                c.query_row("SELECT sha256, size FROM objects WHERE id=?1", [&id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
            })
            .unwrap();
        assert_eq!(
            sha,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(size, 3);
    }
}

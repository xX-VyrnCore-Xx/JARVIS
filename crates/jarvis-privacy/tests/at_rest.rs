//! Objects encrypted at rest (REQ-DATA-001): the database file and its write-ahead log hold no
//! plaintext object content, search and integrity checks still work, and key rotation re-encrypts
//! everything so the old key can no longer read it.

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_privacy::at_rest::{hmac_sha256, ObjectKeys};
use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
use jarvis_store::atrest::ObjectCipher;
use jarvis_store::Store;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const SECRET: &str = "ZEPHYR-QUARTZ-LEDGER-PASSPHRASE";

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jrest-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d.join("jarvis.db")
}

fn raw(path: &PathBuf) -> Vec<u8> {
    let mut all = std::fs::read(path).unwrap_or_default();
    for ext in ["-wal", "-shm"] {
        let mut p = path.clone().into_os_string();
        p.push(ext);
        all.extend(std::fs::read(p).unwrap_or_default());
    }
    all
}

fn contains(hay: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    hay.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn encrypted(tag: &str) -> (Store, Arc<ObjectKeys>, Arc<MemoryKeyStore>, PathBuf) {
    let path = tmp(tag);
    let keys = Arc::new(MemoryKeyStore::default());
    let ring = Arc::new(ObjectKeys::open(keys.clone()).unwrap());
    let store = Store::open(&path).unwrap();
    store.set_cipher(ring.clone());
    (store, ring, keys, path)
}

fn docs(s: &Store) -> Vec<String> {
    [
        format!("meeting notes about {SECRET} and the budget"),
        "grocery list: apples, bread, quartz polish".to_string(),
        "ricetta della nonna: farina, uova e zucchero".to_string(),
    ]
    .iter()
    .map(|d| s.put_object(d.as_bytes()).unwrap())
    .collect()
}

#[test]
fn hmac_matches_the_published_test_vectors() {
    // RFC 4231 test cases 1 and 2.
    let h = |k: &[u8], m: &[u8]| {
        hmac_sha256(k, m)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert_eq!(
        h(&[0x0b; 20], b"Hi There"),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(
        h(b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    // Key longer than the block size is hashed first (test case 6).
    assert_eq!(
        h(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        ),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn test_data_001_the_database_file_and_wal_hold_no_plaintext_object_content() {
    // Control: without a cipher the secret is plainly in the file, so the check below can fail.
    let plain_path = tmp("plain");
    let plain = Store::open(&plain_path).unwrap();
    docs(&plain);
    assert!(
        contains(&raw(&plain_path), SECRET),
        "control must see the plaintext"
    );

    let (store, _ring, _keys, path) = encrypted("enc");
    let ids = docs(&store);
    // Before any checkpoint (content may still be in the WAL) and after one.
    for stage in ["wal", "checkpointed"] {
        if stage == "checkpointed" {
            store.scrub().unwrap();
        }
        let bytes = raw(&path);
        for needle in [
            SECRET,
            "quartz",
            "grocery",
            "apples",
            "farina",
            "nonna",
            "meeting notes",
        ] {
            assert!(
                !contains(&bytes, needle),
                "{stage}: {needle:?} found in the database files"
            );
        }
    }
    // The content is still there for the owner, with its metadata.
    assert_eq!(
        String::from_utf8(store.get_object(&ids[0]).unwrap().unwrap()).unwrap(),
        format!("meeting notes about {SECRET} and the budget")
    );
    assert_eq!(store.get_object("missing").unwrap(), None);
    assert!(store.verify_objects().unwrap().is_empty());
    let size: i64 = store
        .read(|c| {
            c.query_row("SELECT size FROM objects WHERE id=?1", [&ids[1]], |r| {
                r.get(0)
            })
        })
        .unwrap();
    assert_eq!(
        size as usize,
        "grocery list: apples, bread, quartz polish".len()
    );
    // Index terms are blinded tags, not words.
    let terms: Vec<String> = store
        .read(|c| {
            c.prepare("SELECT term FROM derived_index")?
                .query_map([], |r| r.get(0))?
                .collect()
        })
        .unwrap();
    assert!(
        !terms.is_empty() && terms.iter().all(|t| t.starts_with("b1:") && t.len() == 67),
        "{terms:?}"
    );
}

#[test]
fn search_deletion_and_rebuild_still_work_on_encrypted_objects() {
    let (store, _ring, _keys, _path) = encrypted("search");
    let ids = docs(&store);
    assert_eq!(store.search("quartz").unwrap().len(), 2);
    assert_eq!(store.search("ZEPHYR").unwrap(), vec![ids[0].clone()]);
    assert!(store.search("absent").unwrap().is_empty());
    let digest = store.index_digest().unwrap();
    store.rebuild_index().unwrap();
    assert_eq!(
        store.index_digest().unwrap(),
        digest,
        "rebuild reproduces the blinded index"
    );
    assert!(store.delete_object(&ids[0]).unwrap());
    assert!(
        store.search("zephyr").unwrap().is_empty(),
        "no trace of a deleted source"
    );
    assert_eq!(store.search("quartz").unwrap().len(), 1);
}

#[test]
fn tampering_and_swapping_ciphertext_is_detected() {
    let (store, _ring, _keys, _path) = encrypted("tamper");
    let ids = docs(&store);
    // Flip a byte of one object.
    store
        .write(|tx| {
            tx.execute(
                "UPDATE objects SET content = CAST(substr(content,1,20) || CASE WHEN substr(content,21,1)=x'00' THEN x'01' ELSE x'00' END || substr(content,22) AS BLOB) WHERE id=?1",
                [&ids[1]],
            )
        })
        .unwrap();
    assert_eq!(store.verify_objects().unwrap(), vec![ids[1].clone()]);
    assert_eq!(
        store.get_object(&ids[1]).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Move a valid ciphertext to another row: the id is part of the authenticated data.
    store
        .write(|tx| {
            tx.execute(
                "UPDATE objects SET content=(SELECT content FROM objects WHERE id=?1) WHERE id=?2",
                (&ids[0], &ids[2]),
            )
        })
        .unwrap();
    assert!(store.verify_objects().unwrap().contains(&ids[2]));
    assert!(store.get_object(&ids[2]).is_err());
}

#[test]
fn existing_plaintext_objects_are_converted_and_leave_no_plaintext_behind() {
    let path = tmp("convert");
    let store = Store::open(&path).unwrap();
    let old = store
        .put_object(format!("legacy {SECRET} document").as_bytes())
        .unwrap();
    assert!(contains(&raw(&path), SECRET));
    let ring = Arc::new(ObjectKeys::open(Arc::new(MemoryKeyStore::default())).unwrap());
    store.set_cipher(ring.clone());
    // Still found before conversion (plaintext index entries), and new objects are encrypted.
    assert_eq!(store.search("legacy").unwrap(), vec![old.clone()]);
    let fresh = store.put_object(b"fresh note").unwrap();
    assert_eq!(
        store.key_usage().unwrap(),
        vec![(None, 1), (Some("k1".into()), 1)]
    );
    assert_eq!(store.reencrypt_to("k1").unwrap(), 1);
    assert_eq!(store.reencrypt_to("k1").unwrap(), 0, "idempotent");
    assert_eq!(store.key_usage().unwrap(), vec![(Some("k1".into()), 2)]);
    assert!(
        !contains(&raw(&path), SECRET),
        "superseded plaintext must be scrubbed from file and WAL"
    );
    assert!(!contains(&raw(&path), "legacy"));
    assert_eq!(store.search("legacy").unwrap(), vec![old.clone()]);
    assert_eq!(store.search("fresh").unwrap(), vec![fresh]);
    assert!(store.verify_objects().unwrap().is_empty());
}

#[test]
fn test_data_001_rotation_reencrypts_everything_and_the_old_key_cannot_read() {
    let (store, ring, keys, path) = encrypted("rotate");
    let ids = docs(&store);
    // A copy of the database as it was before rotation (an old backup).
    let old_copy = path.with_file_name("before-rotation.db");
    store.backup_to(&old_copy).unwrap();
    assert_eq!(ring.active(), "k1");
    let before = raw(&path);

    assert_eq!(ring.rotate(&store).unwrap(), 3);
    assert_eq!(ring.active(), "k2");
    assert_eq!(store.key_usage().unwrap(), vec![(Some("k2".into()), 3)]);
    assert_ne!(raw(&path), before);
    assert!(!contains(&raw(&path), SECRET));
    assert!(keys.get("objects:key:k1").is_err(), "the old key is gone");
    // Everything is readable and searchable under the new key.
    for (i, id) in ids.iter().enumerate() {
        assert!(store.get_object(id).unwrap().is_some(), "object {i}");
    }
    assert_eq!(store.search("zephyr").unwrap(), vec![ids[0].clone()]);
    assert!(store.verify_objects().unwrap().is_empty());
    // The old backup is sealed under a key that no longer exists: it cannot be read any more.
    let old = Store::open(&old_copy).unwrap();
    old.set_cipher(ring.clone());
    assert_eq!(
        old.get_object(&ids[0]).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert_eq!(old.verify_objects().unwrap().len(), 3);
    // The active key cannot be retired by mistake.
    assert!(ring.retire("k2").is_err());
    // A second rotation works the same way.
    assert_eq!(ring.rotate(&store).unwrap(), 3);
    assert_eq!(ring.active(), "k3");
    assert!(store.get_object(&ids[2]).unwrap().is_some());
}

/// A cipher that fails after `n` seals, to prove a rotation either completes or changes nothing.
struct Failing {
    inner: Arc<ObjectKeys>,
    left: AtomicUsize,
}

impl ObjectCipher for Failing {
    fn active(&self) -> String {
        self.inner.active()
    }
    fn seal(&self, k: &str, a: &[u8], p: &[u8]) -> Result<Vec<u8>, JarvisError> {
        if self.left.load(Ordering::SeqCst) == 0 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "injected failure",
            ));
        }
        self.left.fetch_sub(1, Ordering::SeqCst);
        self.inner.seal(k, a, p)
    }
    fn open(&self, k: &str, a: &[u8], b: &[u8]) -> Result<Vec<u8>, JarvisError> {
        self.inner.open(k, a, b)
    }
    fn blind(&self, k: &str, t: &str) -> Result<String, JarvisError> {
        self.inner.blind(k, t)
    }
    fn hash(&self, k: &str, d: &[u8]) -> Result<String, JarvisError> {
        self.inner.hash(k, d)
    }
}

#[test]
fn an_interrupted_rotation_changes_nothing_and_can_be_repeated() {
    let (store, ring, keys, _path) = encrypted("interrupted");
    let ids = docs(&store);
    let new = ring.create_next().unwrap();
    ring.activate(&new).unwrap();
    store.set_cipher(Arc::new(Failing {
        inner: ring.clone(),
        left: AtomicUsize::new(2),
    }));
    assert!(store.reencrypt_to(&new).is_err());
    // All-or-nothing: every object is still under the old key, which has not been retired.
    assert_eq!(store.key_usage().unwrap(), vec![(Some("k1".into()), 3)]);
    assert!(keys.get("objects:key:k1").is_ok());
    for id in &ids {
        assert!(store.get_object(id).unwrap().is_some());
    }
    // Repeat after the fault is gone (what startup does): converges, then the old key can go.
    store.set_cipher(ring.clone());
    assert_eq!(store.reencrypt_to(&new).unwrap(), 3);
    ring.retire("k1").unwrap();
    assert_eq!(store.search("zephyr").unwrap(), vec![ids[0].clone()]);
}

#[test]
fn encrypted_data_without_its_key_is_unreadable_not_silently_empty() {
    let (store, _ring, _keys, path) = encrypted("nokey");
    let id = store.put_object(b"private words here").unwrap();
    drop(store);
    // Reopened without a cipher: the row is reported as damaged and cannot be read as plaintext.
    let bare = Store::open(&path).unwrap();
    assert!(bare.get_object(&id).is_err());
    assert_eq!(bare.verify_objects().unwrap(), vec![id.clone()]);
    // Reopened with a different key ring (a fresh keychain): wrong key, refused.
    let other = Arc::new(ObjectKeys::open(Arc::new(MemoryKeyStore::default())).unwrap());
    bare.set_cipher(other);
    assert_eq!(
        bare.get_object(&id).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
}

#[test]
fn rolling_back_the_schema_is_refused_while_encrypted_objects_exist() {
    let (store, _ring, _keys, path) = encrypted("rollback");
    let id = store.put_object(b"must not become unreadable").unwrap();
    let mut c = jarvis_store::rusqlite::Connection::open(&path).unwrap();
    assert!(jarvis_store::migrate::migrate_to(&mut c, 8).is_err());
    let v: u32 = c
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(v, 9, "the failed rollback left the schema as it was");
    drop(c);
    assert!(store.get_object(&id).unwrap().is_some());
    // With only plaintext objects the rollback is allowed.
    let p2 = tmp("rollback-plain");
    let plain = Store::open(&p2).unwrap();
    plain.put_object(b"plain").unwrap();
    drop(plain);
    let mut c = jarvis_store::rusqlite::Connection::open(&p2).unwrap();
    jarvis_store::migrate::migrate_to(&mut c, 8).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn the_key_ring_works_on_a_real_keychain_and_survives_a_restart() {
    use jarvis_privacy::keystore::KeychainStore;
    let path = tmp("keychain");
    let kc_path = path.with_file_name("objects.keychain-db");
    let Ok(kc) = KeychainStore::create_at(&kc_path, "test-only-password", "jarvis-at-rest-test")
    else {
        panic!("a temporary keychain must be creatable on macOS");
    };
    let kc = Arc::new(kc);
    let ring = Arc::new(ObjectKeys::open(kc.clone()).unwrap());
    let store = Store::open(&path).unwrap();
    store.set_cipher(ring.clone());
    let id = store
        .put_object(format!("keychain protected {SECRET}").as_bytes())
        .unwrap();
    ring.rotate(&store).unwrap();
    drop(store);
    // "Restart": a new ring over the same keychain finds the active key and reads the data.
    let again = Arc::new(ObjectKeys::open(kc.clone()).unwrap());
    assert_eq!(again.active(), "k2");
    let store = Store::open(&path).unwrap();
    store.set_cipher(again);
    assert!(contains(&store.get_object(&id).unwrap().unwrap(), SECRET));
    assert!(!contains(&raw(&path), SECRET));
    drop(store);
    drop(ring);
    Arc::try_unwrap(kc).ok().unwrap().destroy();
}

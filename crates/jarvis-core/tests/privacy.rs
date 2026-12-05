//! Privacy end to end through the real core (REQ-PRIVACY-001/002, REQ-SECURITY-004).

use jarvis_contracts::ErrorCode;
use jarvis_core::policy::Gate;
use jarvis_core::recovery::{backup_encrypted, restore_encrypted};
use jarvis_core::{Core, CoreConfig};
use jarvis_privacy::crypto;
#[cfg(target_os = "macos")]
use jarvis_privacy::keystore::KeychainStore;
use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jpv-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn cfg(data: &Path) -> CoreConfig {
    let mut c = CoreConfig::new(data, &PathBuf::from(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    c
}

fn wait(timeout_s: u64, mut f: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(timeout_s) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|w| w == needle.as_bytes())
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

#[test]
fn test_privacy_001_secrets_never_enter_tasks_events_database_or_logs() {
    let canary = format!("canary-{}", "7f3a9c1e5b2d");
    let aws = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    let data = tmp("canary").join("data");
    let mut c = cfg(&data);
    c.registered_secrets = vec![canary.clone()];
    let core = Core::start(c, Gate::default()).unwrap();
    // Payloads carrying the registered canary or a secret-shaped token are refused without echoing them.
    for (i, bad) in [
        format!("100 use {canary}"),
        format!("100 token={aws}"),
        format!("100 key sk-{}", "x".repeat(30)),
    ]
    .iter()
    .enumerate()
    {
        let e = core.submit(bad, &format!("bad-{i}"), 60_000).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument);
        assert!(!e.message.contains(&canary) && !e.message.contains(&aws));
    }
    // Ordinary work, including personal data (confidential, not restricted), still runs.
    let id = core
        .submit("100 mail ann@example.org", "ok", 60_000)
        .unwrap();
    assert!(wait(10, || core.task_state(&id).is_ok_and(|s| s == "DONE")));
    core.shutdown();
    // Nothing the core wrote anywhere under its data directory contains the secrets.
    let mut scanned = 0;
    for f in files_under(&data) {
        let bytes = std::fs::read(&f).unwrap();
        assert!(
            !contains(&bytes, &canary) && !contains(&bytes, &aws),
            "secret found in {}",
            f.display()
        );
        scanned += 1;
    }
    assert!(scanned >= 2, "database and log were scanned");
    let log = std::fs::read_to_string(data.join("core.log")).unwrap();
    assert!(
        log.contains("submit rejected: payload contains restricted data")
            && log.contains("task queued id=")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(data.join("core.log"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

fn populated_backup(root: &Path, keys: &dyn KeyStore, key_id: &str) -> PathBuf {
    let live = root.join("live");
    std::fs::create_dir_all(&live).unwrap();
    let s = jarvis_store::Store::open(&live.join("jarvis.db")).unwrap();
    let sess = s.create_session("core").unwrap();
    s.write(|tx| {
        tx.execute("INSERT INTO tasks(id, session_id, state, revision, deadline) VALUES ('t1', ?1, 'DONE', 1, 1)", [&sess])?;
        jarvis_store::events::publish_in(tx, "t1", "task.queued", b"1")?;
        Ok(())
    })
    .unwrap();
    s.put_object(b"PLAINTEXT-MARKER-the-quick-brown-fox-jumps")
        .unwrap();
    let dir = root.join("bk");
    backup_encrypted(&s, &dir, keys, key_id).unwrap();
    dir
}

#[test]
fn test_privacy_002_encrypted_backup_restores_only_with_the_authorized_key() {
    let root = tmp("enc");
    let keys = MemoryKeyStore::default();
    keys.put("backup-1", &crypto::new_key()).unwrap();
    let dir = populated_backup(&root, &keys, "backup-1");
    // The backup files contain neither the plaintext nor the key.
    for f in files_under(&dir) {
        let b = std::fs::read(&f).unwrap();
        assert!(
            !contains(&b, "PLAINTEXT-MARKER") && !contains(&b, "SQLite format"),
            "{} leaks plaintext",
            f.display()
        );
        assert!(
            !contains(&b, &String::from_utf8_lossy(&keys.get("backup-1").unwrap())),
            "key must not be stored"
        );
    }
    // No key available / a different key: refused, and no profile is left behind.
    let empty = MemoryKeyStore::default();
    let p = root.join("p-nokey");
    assert_eq!(
        restore_encrypted(&dir, &p, &empty).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert!(!p.exists());
    let wrong = MemoryKeyStore::default();
    wrong.put("backup-1", &crypto::new_key()).unwrap();
    let p = root.join("p-wrong");
    assert_eq!(
        restore_encrypted(&dir, &p, &wrong).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    assert!(!p.exists());
    // Tampered ciphertext, tampered manifest (key id / schema version swap): refused.
    let tampered = root.join("bk-t");
    std::fs::create_dir_all(&tampered).unwrap();
    let mut ct = std::fs::read(dir.join("jarvis.db.enc")).unwrap();
    let mid = ct.len() / 2;
    ct[mid] ^= 1;
    std::fs::write(tampered.join("jarvis.db.enc"), ct).unwrap();
    std::fs::copy(dir.join("MANIFEST"), tampered.join("MANIFEST")).unwrap();
    assert!(restore_encrypted(&tampered, &root.join("p-t"), &keys).is_err());
    let swapped = root.join("bk-s");
    std::fs::create_dir_all(&swapped).unwrap();
    std::fs::copy(dir.join("jarvis.db.enc"), swapped.join("jarvis.db.enc")).unwrap();
    let m = std::fs::read_to_string(dir.join("MANIFEST")).unwrap();
    let ver = jarvis_store::migrate::LATEST;
    std::fs::write(
        swapped.join("MANIFEST"),
        m.replace(
            &format!("schema_version={ver}"),
            &format!("schema_version={}", ver - 1),
        ),
    )
    .unwrap();
    assert!(
        restore_encrypted(&swapped, &root.join("p-s"), &keys).is_err(),
        "context is bound to the ciphertext"
    );
    // A plaintext backup cannot be passed off as an encrypted one.
    assert!(restore_encrypted(&root.join("nope"), &root.join("p-n"), &keys).is_err());
    // The authorized key restores everything, verified.
    let p = root.join("p-ok");
    let rep = restore_encrypted(&dir, &p, &keys).unwrap();
    assert_eq!(
        (rep.schema_version, rep.objects_verified),
        (jarvis_store::migrate::LATEST, 1)
    );
    assert!(rep.tasks.contains(&("DONE".to_string(), 1)));
    // Backing up requires a key that exists.
    let s = jarvis_store::Store::open(&p.join("jarvis.db")).unwrap();
    assert!(backup_encrypted(&s, &root.join("bk2"), &empty, "backup-1").is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn test_privacy_002_backup_key_can_live_in_the_native_keychain() {
    let root = tmp("keychain");
    let kc_path = root.join("test.keychain-db");
    let kc = KeychainStore::create_at(&kc_path, "test-only-password", "dev.jarvis.test.backup")
        .expect("temp keychain");
    kc.put("backup-kc", &crypto::new_key()).unwrap();
    let dir = populated_backup(&root, &kc, "backup-kc");
    let rep = restore_encrypted(&dir, &root.join("p"), &kc).unwrap();
    assert_eq!(rep.objects_verified, 1);
    // Once the key is removed from the keychain the backup is unreadable.
    kc.delete("backup-kc").unwrap();
    let e = restore_encrypted(&dir, &root.join("p2"), &kc).unwrap_err();
    assert_eq!(e.code, ErrorCode::PermissionDenied);
    kc.destroy();
}

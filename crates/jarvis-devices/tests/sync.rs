use jarvis_devices::{Devices, Put, Sync};
use jarvis_security::provenance;
use jarvis_store::Store;

const T: i64 = 1_000_000;
const DAY: i64 = 86_400_000;

fn store(name: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jarvis-sync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("s.db")).unwrap()
}

fn pair(d: &Devices, name: &str) -> String {
    let (_, pk) = provenance::generate();
    let id = d.request_pairing(name, &pk, &["sync"], T).unwrap();
    d.approve("owner", &id, T + DAY, T).unwrap();
    id
}

#[test]
fn test_devices_002_concurrent_changes_report_conflict_and_reconnect_resumes_from_cursor() {
    let s = store("sync");
    let (d, y) = (Devices::new(&s), Sync::new(&s));
    let (phone, laptop) = (pair(&d, "phone"), pair(&d, "laptop"));
    let k = "preference/theme";

    // Both start from nothing; the first write wins and the second is told what the core holds.
    assert!(matches!(
        y.put(&phone, k, 0, "dark", T).unwrap(),
        Put::Accepted { rev: 1, .. }
    ));
    match y.put(&laptop, k, 0, "light", T + 1).unwrap() {
        Put::Conflict { current } => assert_eq!((current.rev, current.value.as_str()), (1, "dark")),
        other => panic!("expected a conflict, got {other:?}"),
    }
    assert_eq!(
        y.get(k).unwrap().unwrap().value,
        "dark",
        "a conflict changes nothing"
    );

    // Writing again on the revision it learned works, and a stale revision conflicts again.
    assert!(matches!(
        y.put(&laptop, k, 1, "light", T + 2).unwrap(),
        Put::Accepted { rev: 2, .. }
    ));
    assert!(matches!(
        y.put(&phone, k, 1, "dark", T + 3).unwrap(),
        Put::Conflict { .. }
    ));

    // The phone goes away having applied only the first change.
    y.put(&laptop, "task/t1", 0, "queued", T + 4).unwrap();
    y.put(&laptop, "session/s1", 0, "open", T + 5).unwrap();
    let all = y.changes_since(&phone, 0, 100, T + 6).unwrap();
    assert_eq!(all.len(), 4);
    assert!(all.windows(2).all(|w| w[0].cursor < w[1].cursor));
    y.ack(&phone, all[0].cursor, T + 6).unwrap();
    y.ack(&phone, 0, T + 7).unwrap(); // never moves backwards
    assert_eq!(y.resume_cursor(&phone, T + 8).unwrap(), all[0].cursor);

    // On reconnect it gets exactly what it missed, in order, once.
    let missed = y
        .changes_since(&phone, y.resume_cursor(&phone, T + 9).unwrap(), 100, T + 9)
        .unwrap();
    let keys: Vec<_> = missed
        .iter()
        .map(|c| (c.item.key.as_str(), c.item.rev))
        .collect();
    assert_eq!(
        keys,
        vec![("preference/theme", 2), ("task/t1", 1), ("session/s1", 1)]
    );
    y.ack(&phone, missed.last().unwrap().cursor, T + 10)
        .unwrap();
    assert!(y
        .changes_since(
            &phone,
            y.resume_cursor(&phone, T + 11).unwrap(),
            100,
            T + 11
        )
        .unwrap()
        .is_empty());
    assert_eq!(
        y.changes_since(&phone, 0, 2, T + 12).unwrap().len(),
        2,
        "limit applies"
    );

    // A new write after the ack shows up next time.
    y.put(&laptop, k, 2, "auto", T + 13).unwrap();
    let c = y.resume_cursor(&phone, T + 14).unwrap();
    assert_eq!(y.changes_since(&phone, c, 10, T + 14).unwrap().len(), 1);

    // Only paired, approved devices sync; revoked ones lose access at once.
    assert!(y.put("dev-unknown", k, 0, "x", T).is_err());
    assert!(y.changes_since("dev-unknown", 0, 1, T).is_err());
    d.revoke("owner", &laptop, T + 15).unwrap();
    assert!(y.put(&laptop, k, 3, "x", T + 16).is_err());
    assert!(y.resume_cursor(&laptop, T + 16).is_err());

    // Bad keys, huge values and secrets are refused; a handoff carries a reference instead.
    assert!(y.put(&phone, "other/x", 0, "v", T + 17).is_err());
    assert!(y.put(&phone, "task/", 0, "v", T + 17).is_err());
    assert!(y.put(&phone, "task/a b", 0, "v", T + 17).is_err());
    assert!(y
        .put(&phone, "task/big", 0, &"x".repeat(70_000), T + 17)
        .is_err());
    let secret = format!("-----{} PRIVATE KEY-----\nabc", "begin".to_uppercase());
    let e = y.put(&phone, "task/s", 0, &secret, T + 17).unwrap_err();
    assert!(!format!("{e:?}").contains("PRIVATE KEY"));
    assert!(y.get("task/s").unwrap().is_none());
    assert!(matches!(
        y.put(&phone, "task/s", 0, "ref:vault/item-7", T + 18)
            .unwrap(),
        Put::Accepted { .. }
    ));
}

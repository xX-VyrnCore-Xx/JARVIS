use jarvis_contracts::ErrorCode;
use jarvis_devices::{export_state, Devices, MockClient, Sync, SPATIAL_CAPABILITY};
use jarvis_security::provenance;
use jarvis_store::Store;

const T: i64 = 1_000_000;
const DAY: i64 = 86_400_000;

fn store(name: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jarvis-spatial-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("s.db")).unwrap()
}

fn pair(d: &Devices, name: &str, caps: &[&str]) -> String {
    let (_, pk) = provenance::generate();
    let id = d.request_pairing(name, &pk, caps, T).unwrap();
    d.approve("owner", &id, T + DAY, T).unwrap();
    id
}

/// Everything a client could change, as one string.
fn fingerprint(s: &Store) -> String {
    s.read(|c| {
        let mut out = String::new();
        for t in [
            "dev_sync",
            "dev_sync_log",
            "dev_cursors",
            "dev_devices",
            "dev_grants",
            "dev_results",
        ] {
            let mut st = c.prepare(&format!("SELECT * FROM {t}"))?;
            let n = st.column_count();
            let rows = st.query_map([], |r| {
                (0..n)
                    .map(|i| {
                        r.get::<_, rusqlite::types::Value>(i)
                            .map(|v| format!("{v:?}"))
                    })
                    .collect::<rusqlite::Result<Vec<_>>>()
            })?;
            for r in rows {
                out.push_str(&format!("{t}:{:?}\n", r?));
            }
        }
        Ok(out)
    })
    .unwrap()
}

#[test]
fn test_platforms_002_a_spatial_client_consumes_versioned_state_without_changing_the_core() {
    let s = store("spatial");
    let (d, y) = (Devices::new(&s), Sync::new(&s));
    let writer = pair(&d, "phone", &["sync"]);
    let eyes = pair(&d, "headset", &[SPATIAL_CAPABILITY]);
    y.put(&writer, "session/s1", 0, "open", T).unwrap();
    y.put(&writer, "task/t1", 0, "queued", T + 1).unwrap();
    y.put(&writer, "preference/theme", 0, "dark", T + 2)
        .unwrap();

    // Reading changes nothing in the core, whichever version is asked for.
    let before = fingerprint(&s);
    let (v1, v2) = (
        export_state(&s, &eyes, 1, T + 3).unwrap(),
        export_state(&s, &eyes, 2, T + 3).unwrap(),
    );
    assert_eq!(fingerprint(&s), before);
    assert!(v2.contains("generated_at") && v2.contains("\"kind\"") && !v1.contains("generated_at"));

    // The client reads both versions and builds the same scene: v2's additions are ignored.
    let (mut a, mut b) = (MockClient::new(), MockClient::new());
    a.load(&v1).unwrap();
    b.load(&v2).unwrap();
    assert_eq!(a.scene(), b.scene());
    assert_eq!(a.scene().len(), 3);
    assert_eq!(a.scene()["task/t1"].label, "queued");
    assert_eq!((a.cursor(), b.cursor()), (3, 3));

    // A version the client does not know, a missing version and garbage are refused, and the
    // scene it already had survives.
    let future = v1.replace("\"schema\":1", "\"schema\":3");
    assert_eq!(
        a.load(&future).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
    assert_eq!(
        a.load("{\"cursor\":1,\"items\":[]}").unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        a.load("not json").unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        a.load("{\"schema\":1,\"cursor\":1,\"items\":[{\"key\":\"k\"}]}")
            .unwrap_err()
            .code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(a.scene().len(), 3);

    // The client keeps up from the change feed alone and ends where a fresh read would.
    y.put(&writer, "task/t1", 1, "running", T + 4).unwrap();
    y.put(&writer, "session/s2", 0, "open", T + 5).unwrap();
    let news = y.changes_since(&eyes, a.cursor(), 100, T + 6).unwrap();
    assert_eq!(news.len(), 2);
    a.apply(&news);
    a.apply(&news); // delivered twice: no effect
    let mut fresh = MockClient::new();
    fresh
        .load(&export_state(&s, &eyes, 1, T + 6).unwrap())
        .unwrap();
    assert_eq!(a.scene(), fresh.scene());
    assert_eq!(a.cursor(), fresh.cursor());
    let old = y.changes_since(&eyes, 0, 1, T + 6).unwrap();
    a.apply(&old); // an old revision never replaces a newer one
    assert_eq!(a.scene(), fresh.scene());

    // The core refuses a version it does not publish, a device that is not approved, and one
    // that does not offer spatial.view.
    assert_eq!(
        export_state(&s, &eyes, 9, T).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
    assert!(export_state(&s, "dev-unknown", 1, T).is_err());
    assert_eq!(
        export_state(&s, &writer, 1, T).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
    d.revoke("owner", &eyes, T + 7).unwrap();
    assert!(export_state(&s, &eyes, 1, T + 8).is_err());
}

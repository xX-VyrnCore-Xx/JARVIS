use jarvis_contracts::ErrorCode;
use jarvis_devices::{result_message, route, Delegation, Devices, GrantRequest, Op, Route};
use jarvis_security::provenance;
use jarvis_store::Store;

const T: i64 = 1_000_000;
const HOUR: i64 = 3_600_000;
const DAY: i64 = 86_400_000;

fn store(name: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jarvis-deleg-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("s.db")).unwrap()
}

fn pair(d: &Devices, name: &str, caps: &[&str]) -> (String, String) {
    let (sk, pk) = provenance::generate();
    let id = d.request_pairing(name, &pk, caps, T).unwrap();
    d.approve("owner", &id, T + 3 * DAY, T).unwrap();
    (id, sk)
}

fn sign(sk: &str, g: &str, at: i64, out: &str) -> String {
    provenance::sign(sk, &result_message(g, at, out)).unwrap()
}

#[test]
fn test_devices_003_offline_client_cannot_dispatch_core_only_operation_and_says_why() {
    // Offline: local capabilities work, core-only operations are refused with the reason.
    assert_eq!(
        route(Op::Local("camera"), false, &["camera"]).unwrap(),
        Route::Local
    );
    assert_eq!(
        route(Op::CoreOnly("run.workflow"), true, &[]).unwrap(),
        Route::Core
    );
    let e = route(Op::CoreOnly("run.workflow"), false, &["camera"]).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    let text = format!("{e:?}");
    assert!(
        text.contains("core host is unreachable") && text.contains("not queued"),
        "{text}"
    );
    let e = route(Op::Local("microphone"), true, &["camera"]).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);

    let s = store("deleg");
    let (d, g) = (Devices::new(&s), Delegation::new(&s));
    let (id, sk) = pair(&d, "phone", &["camera", "notify"]);

    // Grants: owner only, a capability the device offers, bounded in time, uses and scope.
    assert!(g
        .issue(
            "agent:x",
            &GrantRequest {
                device: &id,
                capability: "camera",
                scope: "photo",
                ttl_ms: HOUR,
                max_uses: 2
            },
            T
        )
        .is_err());
    assert_eq!(
        g.issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "microphone",
                scope: "x",
                ttl_ms: HOUR,
                max_uses: 2
            },
            T
        )
        .unwrap_err()
        .code,
        ErrorCode::CapabilityUnavailable
    );
    assert!(g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "camera",
                scope: "x",
                ttl_ms: 0,
                max_uses: 2
            },
            T
        )
        .is_err());
    assert!(g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "camera",
                scope: "x",
                ttl_ms: DAY + 1,
                max_uses: 2
            },
            T
        )
        .is_err());
    assert!(g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "camera",
                scope: "x",
                ttl_ms: HOUR,
                max_uses: 0
            },
            T
        )
        .is_err());
    assert!(g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "camera",
                scope: "x",
                ttl_ms: HOUR,
                max_uses: 101
            },
            T
        )
        .is_err());
    assert!(g
        .issue(
            "owner",
            &GrantRequest {
                device: "dev-unknown",
                capability: "camera",
                scope: "x",
                ttl_ms: HOUR,
                max_uses: 2
            },
            T
        )
        .is_err());
    let secret = format!("-----{} PRIVATE KEY-----", "begin".to_uppercase());
    assert!(g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "camera",
                scope: &secret,
                ttl_ms: HOUR,
                max_uses: 2
            },
            T
        )
        .is_err());
    let grant = g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "camera",
                scope: "take one photo",
                ttl_ms: HOUR,
                max_uses: 2,
            },
            T,
        )
        .unwrap();
    assert_eq!(grant.expires_at, T + HOUR);

    // A signed result is accepted; another key's, a changed output and a stranger's grant are not.
    g.submit(
        &id,
        &grant.id,
        T + 10,
        "photo-1",
        &sign(&sk, &grant.id, T + 10, "photo-1"),
        T + 10,
    )
    .unwrap();
    let (other, _) = provenance::generate();
    assert!(g
        .submit(
            &id,
            &grant.id,
            T + 11,
            "photo-2",
            &sign(&other, &grant.id, T + 11, "photo-2"),
            T + 11
        )
        .is_err());
    assert!(g
        .submit(
            &id,
            &grant.id,
            T + 11,
            "photo-3",
            &sign(&sk, &grant.id, T + 11, "photo-2"),
            T + 11
        )
        .is_err());
    let (id2, sk2) = pair(&d, "tablet", &["camera"]);
    assert!(g
        .submit(
            &id2,
            &grant.id,
            T + 12,
            "x",
            &sign(&sk2, &grant.id, T + 12, "x"),
            T + 12
        )
        .is_err());
    assert!(g
        .submit(
            &id,
            "grant-none",
            T + 12,
            "x",
            &sign(&sk, "grant-none", T + 12, "x"),
            T + 12
        )
        .is_err());
    assert!(g
        .submit(
            &id,
            &grant.id,
            T + 12,
            &secret,
            &sign(&sk, &grant.id, T + 12, &secret),
            T + 12
        )
        .is_err());

    // The second use works, the third finds none left.
    g.submit(
        &id,
        &grant.id,
        T + 13,
        "photo-2",
        &sign(&sk, &grant.id, T + 13, "photo-2"),
        T + 13,
    )
    .unwrap();
    let e = g
        .submit(
            &id,
            &grant.id,
            T + 14,
            "photo-3",
            &sign(&sk, &grant.id, T + 14, "photo-3"),
            T + 14,
        )
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::ResourceExhausted);
    assert_eq!(g.results(&grant.id).unwrap().len(), 2);

    // Offline work is reconciled on reconnect: judged by the grant's time when it was made, not
    // when it arrives, and never for a device that has been revoked since.
    let late = g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "notify",
                scope: "tell me",
                ttl_ms: HOUR,
                max_uses: 5,
            },
            T + 20,
        )
        .unwrap();
    let made = T + 20 + HOUR / 2;
    let back = T + 20 + 2 * HOUR;
    g.submit(
        &id,
        &late.id,
        made,
        "sent",
        &sign(&sk, &late.id, made, "sent"),
        back,
    )
    .unwrap();
    let after = T + 20 + HOUR;
    assert!(
        g.submit(
            &id,
            &late.id,
            after,
            "sent",
            &sign(&sk, &late.id, after, "sent"),
            back
        )
        .is_err(),
        "made after the grant ended"
    );
    assert!(
        g.submit(
            &id,
            &late.id,
            T + 19,
            "sent",
            &sign(&sk, &late.id, T + 19, "sent"),
            back
        )
        .is_err(),
        "made before the grant began"
    );
    d.revoke("owner", &id, back + 1).unwrap();
    assert!(g
        .submit(
            &id,
            &late.id,
            made + 1,
            "sent",
            &sign(&sk, &late.id, made + 1, "sent"),
            back + 2
        )
        .is_err());
    assert!(g
        .issue(
            "owner",
            &GrantRequest {
                device: &id,
                capability: "notify",
                scope: "x",
                ttl_ms: HOUR,
                max_uses: 1
            },
            back + 3
        )
        .is_err());
}

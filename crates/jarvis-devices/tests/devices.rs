use jarvis_devices::{challenge_message, Devices, State, CHALLENGE_TTL_MS};
use jarvis_security::provenance;
use jarvis_store::Store;

const T: i64 = 1_000_000;
const DAY: i64 = 86_400_000;

fn store(name: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jarvis-dev-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("s.db")).unwrap()
}

fn answer(sk: &str, id: &str, nonce: &str) -> String {
    provenance::sign(sk, &challenge_message(id, nonce)).unwrap()
}

#[test]
fn test_devices_001_unpaired_or_revoked_device_cannot_connect() {
    let s = store("pair");
    let d = Devices::new(&s);
    let (sk, pk) = provenance::generate();

    // Never paired: no challenge, and a made-up one is refused.
    assert!(d.challenge("dev-0000000000000000", T).is_err());
    assert!(d.connect("dev-0000000000000000", "00", "00", T).is_err());

    // Asking is not enough.
    let id = d
        .request_pairing("phone", &pk, &["notify", "camera"], T)
        .unwrap();
    assert_eq!(d.request_pairing("phone", &pk, &["notify"], T).unwrap(), id);
    assert_eq!(d.list().unwrap().len(), 1);
    assert_eq!(d.list().unwrap()[0].state, State::Pending);
    assert!(
        d.challenge(&id, T).is_err(),
        "pending device gets no challenge"
    );

    // Only the owner approves; the approval must end in the future.
    assert!(d.approve("agent:x", &id, T + DAY, T).is_err());
    assert!(d.approve("owner", &id, T, T).is_err());
    d.approve("owner", &id, T + DAY, T).unwrap();

    // An approved device proves its key with a fresh challenge.
    let n = d.challenge(&id, T + 1).unwrap();
    let dev = d.connect(&id, &n, &answer(&sk, &id, &n), T + 2).unwrap();
    assert_eq!(dev.capabilities, vec!["notify", "camera"]);

    // The same answer cannot be replayed.
    assert!(d.connect(&id, &n, &answer(&sk, &id, &n), T + 3).is_err());

    // Someone else's key, a wrong message and a late answer are all refused, and spend the nonce.
    let (other, _) = provenance::generate();
    let n = d.challenge(&id, T + 4).unwrap();
    assert!(d.connect(&id, &n, &answer(&other, &id, &n), T + 5).is_err());
    assert!(
        d.connect(&id, &n, &answer(&sk, &id, &n), T + 6).is_err(),
        "a failed try spends the nonce"
    );
    let n = d.challenge(&id, T + 7).unwrap();
    assert!(d
        .connect(&id, &n, &answer(&sk, &id, "other"), T + 8)
        .is_err());
    let n = d.challenge(&id, T + 9).unwrap();
    let late = T + 9 + CHALLENGE_TTL_MS + 1;
    assert!(d.connect(&id, &n, &answer(&sk, &id, &n), late).is_err());

    // An approval that has expired no longer works.
    let n = d.challenge(&id, T + DAY - 1).unwrap();
    assert!(d.connect(&id, &n, &answer(&sk, &id, &n), T + DAY).is_err());
    assert!(d.challenge(&id, T + DAY).is_err());

    // Revocation: at once, also for a challenge already issued, and for good.
    d.approve("owner", &id, T + 2 * DAY, T + DAY).unwrap();
    let n = d.challenge(&id, T + DAY + 1).unwrap();
    assert!(d.revoke("agent:x", &id, T + DAY + 2).is_err());
    d.revoke("owner", &id, T + DAY + 2).unwrap();
    assert!(d
        .connect(&id, &n, &answer(&sk, &id, &n), T + DAY + 3)
        .is_err());
    assert!(d.challenge(&id, T + DAY + 4).is_err());
    assert!(d.approve("owner", &id, T + 3 * DAY, T + DAY + 5).is_err());
    assert!(d.request_pairing("phone", &pk, &[], T + DAY + 6).is_err());
    assert_eq!(d.list().unwrap()[0].state, State::Revoked);
    assert!(d.revoke("owner", "dev-nope", T).is_err());

    // Bad requests are refused without echoing values.
    assert!(d.request_pairing("", &pk, &[], T).is_err());
    assert!(d.request_pairing("x", "not-a-key", &[], T).is_err());
    let (_, pk2) = provenance::generate();
    assert!(d.request_pairing("x", &pk2, &["Bad Cap"], T).is_err());
    let e = d
        .request_pairing("x", "secret-looking-value", &[], T)
        .unwrap_err();
    assert!(!format!("{e:?}").contains("secret-looking-value"));
}

//! Integration catalog and connector runtime (REQ-INTEGRATIONS-001/002), against scripted
//! transports only: no network, no real credentials.

use jarvis_contracts::ErrorCode;
use jarvis_integrations::{
    catalog, Access, Candidate, Circuit, Policy, Reply, Runtime, Status, Transport,
};
use jarvis_privacy::connector::Connectors;
use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
use jarvis_security::policy::Risk;
use jarvis_store::Store;
use jarvis_tools::Effects;
use std::cell::RefCell;
use std::collections::VecDeque;

fn store(tag: &str) -> Store {
    let d = std::env::temp_dir().join(format!("jin-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    Store::open(&d.join("jarvis.db")).unwrap()
}

/// Replays recorded replies in order and remembers every credential it was called with.
struct Script {
    replies: RefCell<VecDeque<Reply>>,
    seen: RefCell<Vec<Vec<u8>>>,
    refresh: RefCell<Vec<Result<Vec<u8>, String>>>,
    refreshes: RefCell<u32>,
}
impl Script {
    fn new(replies: Vec<Reply>) -> Self {
        Self {
            replies: RefCell::new(replies.into()),
            seen: RefCell::default(),
            refresh: RefCell::default(),
            refreshes: RefCell::default(),
        }
    }
    fn calls(&self) -> usize {
        self.seen.borrow().len()
    }
}
impl Transport for Script {
    fn call(&self, credential: &[u8], _resource: &str) -> Reply {
        self.seen.borrow_mut().push(credential.to_vec());
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or(Reply::Failed)
    }
    fn refresh(&self, _credential: &[u8]) -> Result<Vec<u8>, String> {
        *self.refreshes.borrow_mut() += 1;
        self.refresh
            .borrow_mut()
            .pop()
            .unwrap_or(Err("no refresh".into()))
    }
}

fn ok() -> Reply {
    Reply::Ok("data".into())
}
fn code<T>(r: Result<T, jarvis_contracts::JarvisError>) -> ErrorCode {
    r.err().expect("expected an error").code
}
fn setup(tag: &str) -> (Store, MemoryKeyStore) {
    let (s, k) = (store(tag), MemoryKeyStore::default());
    Connectors {
        store: &s,
        keys: &k,
    }
    .register("cal", &["read"], b"tok-1")
    .unwrap();
    (s, k)
}

const DOMAINS: [&str; 15] = [
    "AI Providers",
    "Operating Systems",
    "Web Browsers",
    "Email & Messaging",
    "Calendar & Productivity",
    "Cloud Storage",
    "Developer Platforms",
    "Infrastructure",
    "Databases",
    "Office & Documents",
    "Smart Home & IoT",
    "Media Services",
    "Business Services",
    "Finance Services",
    "External APIs",
];

#[test]
fn test_integrations_001_all_fifteen_domains_are_registered_with_status_and_capabilities() {
    let c = catalog();
    assert_eq!(c.iter().map(|d| d.name).collect::<Vec<_>>(), DOMAINS);
    let mut ids = std::collections::BTreeSet::new();
    for d in &c {
        assert!(!d.capabilities.is_empty(), "{}", d.name);
        // Nothing is claimed to work: no real connector exists yet.
        assert_eq!(d.status, Status::Planned, "{}", d.name);
        for cap in &d.capabilities {
            assert!(
                cap.id.starts_with(d.key) && cap.id[d.key.len()..].starts_with('.'),
                "{}",
                cap.id
            );
            assert!(ids.insert(cap.id), "duplicate {}", cap.id);
            // Writing needs at least R2 and anything that leaves the machine at least R3.
            match cap.effects {
                Effects::Read => {}
                Effects::Write => assert!(cap.risk >= Risk::R2, "{}", cap.id),
                Effects::External => assert!(cap.risk >= Risk::R3, "{}", cap.id),
            }
        }
        // Official APIs first, then accessibility, then (authorized) computer use.
        assert_eq!(d.access.first(), Some(&Access::OfficialApi), "{}", d.name);
        let ranks: Vec<u8> = d.access.iter().map(|a| a.rank()).collect();
        assert!(ranks.windows(2).all(|w| w[0] < w[1]), "{}", d.name);
    }
    assert!(
        c.iter()
            .any(|d| d.name == "Finance Services"
                && d.capabilities.iter().all(|x| x.risk >= Risk::R3))
    );
}

#[test]
fn test_integrations_002_revocation_stops_access_even_behind_an_open_circuit() {
    let (s, k) = setup("revoke");
    let rt = Runtime::new(&s, &k, Policy::default());
    let t = Script::new(vec![ok()]);
    assert_eq!(rt.call("cal", "read", "events", &t, 0).unwrap(), "data");
    assert_eq!(
        code(rt.call("cal", "write", "events", &t, 0)),
        ErrorCode::PermissionDenied
    );
    assert!(rt.revoke("cal").unwrap());
    for i in 0..3 {
        assert_eq!(
            code(rt.call("cal", "read", "events", &t, i)),
            ErrorCode::PermissionDenied
        );
    }
    assert_eq!(t.calls(), 1, "nothing reached the service after revocation");
    assert!(
        k.get("connector:cal").is_err(),
        "the credential is destroyed"
    );
    // A revoked connector with a broken circuit still reports a denial, not a retry hint.
    let (s2, k2) = setup("revoke2");
    let rt2 = Runtime::new(&s2, &k2, Policy::default());
    let bad = Script::new(vec![]);
    for _ in 0..5 {
        let _ = rt2.call("cal", "read", "x", &bad, 0);
    }
    assert_eq!(rt2.health("cal", 1).unwrap().circuit, Circuit::Open);
    rt2.revoke("cal").unwrap();
    assert_eq!(
        code(rt2.call("cal", "read", "x", &bad, 2)),
        ErrorCode::PermissionDenied
    );
}

#[test]
fn test_integrations_002_a_429_honors_retry_after_and_backs_off_without_it() {
    let (s, k) = setup("429");
    let rt = Runtime::new(&s, &k, Policy::default());
    let t = Script::new(vec![
        Reply::RateLimited {
            retry_after_ms: Some(5_000),
        },
        ok(),
    ]);
    assert_eq!(
        code(rt.call("cal", "read", "x", &t, 1_000)),
        ErrorCode::ResourceExhausted
    );
    assert_eq!(
        rt.health("cal", 1_000).unwrap().retry_not_before_ms,
        Some(6_000)
    );
    // Until the time the service named, nothing is sent.
    for now in [1_001, 3_000, 5_999] {
        assert_eq!(
            code(rt.call("cal", "read", "x", &t, now)),
            ErrorCode::ResourceExhausted
        );
    }
    assert_eq!(t.calls(), 1);
    assert_eq!(rt.call("cal", "read", "x", &t, 6_000).unwrap(), "data");
    assert_eq!(rt.health("cal", 6_000).unwrap().retry_not_before_ms, None);
    // No Retry-After: 1 s, 2 s, 4 s, ... up to the cap; a success starts over.
    let t = Script::new(vec![
        Reply::RateLimited {
            retry_after_ms: None,
        },
        Reply::RateLimited {
            retry_after_ms: None,
        },
        Reply::RateLimited {
            retry_after_ms: None,
        },
        ok(),
        Reply::RateLimited {
            retry_after_ms: None,
        },
    ]);
    let mut now = 10_000;
    for wait in [1_000, 2_000, 4_000] {
        assert_eq!(
            code(rt.call("cal", "read", "x", &t, now)),
            ErrorCode::ResourceExhausted
        );
        assert_eq!(
            rt.health("cal", now).unwrap().retry_not_before_ms,
            Some(now + wait)
        );
        now += wait;
    }
    assert!(rt.call("cal", "read", "x", &t, now).is_ok());
    let _ = rt.call("cal", "read", "x", &t, now + 1);
    assert_eq!(
        rt.health("cal", now + 1).unwrap().retry_not_before_ms,
        Some(now + 1 + 1_000)
    );
    // An absurd Retry-After is capped, and rate limiting alone never opens the circuit.
    let pol = Policy::default();
    let t = Script::new(vec![Reply::RateLimited {
        retry_after_ms: Some(u64::MAX / 2),
    }]);
    let later = 100_000;
    let _ = rt.call("cal", "read", "x", &t, later);
    let nb = rt
        .health("cal", later)
        .unwrap()
        .retry_not_before_ms
        .unwrap();
    assert_eq!(nb, later + i64::try_from(pol.max_retry_after_ms).unwrap());
    assert_eq!(rt.health("cal", later).unwrap().circuit, Circuit::Closed);
}

#[test]
fn the_circuit_opens_after_repeated_failures_and_probes_once_after_the_cooldown() {
    let (s, k) = setup("breaker");
    let pol = Policy::default();
    let rt = Runtime::new(&s, &k, pol);
    // A success in between resets the count.
    let t = Script::new(vec![
        Reply::Failed,
        Reply::Failed,
        Reply::Failed,
        Reply::Failed,
        ok(),
        Reply::Failed,
        Reply::Failed,
        Reply::Failed,
        Reply::Failed,
    ]);
    for i in 0..9 {
        let _ = rt.call("cal", "read", "x", &t, i);
    }
    assert_eq!(rt.health("cal", 9).unwrap().circuit, Circuit::Closed);
    assert_eq!(rt.health("cal", 9).unwrap().failures, 4);
    // The fifth in a row opens it; while open nothing is sent.
    let t = Script::new(vec![Reply::Failed, ok(), ok()]);
    assert_eq!(
        code(rt.call("cal", "read", "x", &t, 100)),
        ErrorCode::CapabilityUnavailable
    );
    assert_eq!(rt.health("cal", 100).unwrap().circuit, Circuit::Open);
    for now in [101, 15_000, 100 + pol.cooldown_ms as i64 - 1] {
        assert_eq!(
            code(rt.call("cal", "read", "x", &t, now)),
            ErrorCode::ResourceExhausted
        );
    }
    assert_eq!(t.calls(), 1);
    // The state survives a restart (a new runtime over the same database).
    let rt = Runtime::new(&s, &k, pol);
    assert_eq!(rt.health("cal", 101).unwrap().circuit, Circuit::Open);
    // After the cooldown one probe goes through; a failed probe reopens for a full cooldown.
    let at = 100 + pol.cooldown_ms as i64;
    assert_eq!(rt.health("cal", at).unwrap().circuit, Circuit::HalfOpen);
    let t = Script::new(vec![Reply::Failed, ok()]);
    assert_eq!(
        code(rt.call("cal", "read", "x", &t, at)),
        ErrorCode::CapabilityUnavailable
    );
    assert_eq!(
        code(rt.call("cal", "read", "x", &t, at + 1)),
        ErrorCode::ResourceExhausted
    );
    assert_eq!(t.calls(), 1);
    // A good probe closes it and clears the count.
    let at2 = at + pol.cooldown_ms as i64;
    assert_eq!(rt.call("cal", "read", "x", &t, at2).unwrap(), "data");
    let h = rt.health("cal", at2).unwrap();
    assert_eq!((h.circuit, h.failures), (Circuit::Closed, 0));
}

#[test]
fn an_unauthorized_reply_refreshes_the_token_once_and_the_secret_stays_in_the_key_store() {
    let (s, k) = setup("refresh");
    let rt = Runtime::new(&s, &k, Policy::default());
    let t = Script::new(vec![Reply::Unauthorized, ok()]);
    t.refresh.borrow_mut().push(Ok(b"tok-2-fresh".to_vec()));
    assert_eq!(rt.call("cal", "read", "x", &t, 0).unwrap(), "data");
    assert_eq!(
        *t.seen.borrow(),
        vec![b"tok-1".to_vec(), b"tok-2-fresh".to_vec()]
    );
    assert_eq!(k.get("connector:cal").unwrap(), b"tok-2-fresh");
    let raw = std::fs::read(s.path()).unwrap();
    assert!(
        !raw.windows(11).any(|w| w == b"tok-2-fresh") && !raw.windows(5).any(|w| w == b"tok-1")
    );
    // A second Unauthorized does not loop: one refresh per call, then a typed failure.
    let t = Script::new(vec![Reply::Unauthorized, Reply::Unauthorized, ok()]);
    t.refresh.borrow_mut().push(Ok(b"tok-3".to_vec()));
    assert_eq!(
        code(rt.call("cal", "read", "x", &t, 1)),
        ErrorCode::PermissionDenied
    );
    assert_eq!((*t.refreshes.borrow(), t.calls()), (1, 2));
    // A refresh that fails ends the call with a denial and leaves the old credential alone.
    let t = Script::new(vec![Reply::Unauthorized]);
    t.refresh.borrow_mut().push(Err("boom".into()));
    assert_eq!(
        code(rt.call("cal", "read", "x", &t, 2)),
        ErrorCode::PermissionDenied
    );
    assert_eq!(k.get("connector:cal").unwrap(), b"tok-3");
}

#[test]
fn fallback_follows_the_access_order_and_never_crosses_a_denial() {
    let (s, k) = (store("fallback"), MemoryKeyStore::default());
    let c = Connectors {
        store: &s,
        keys: &k,
    };
    for n in ["api", "ax", "cu"] {
        c.register(n, &["read"], n.as_bytes()).unwrap();
    }
    let rt = Runtime::new(&s, &k, Policy::default());
    let api = Script::new(vec![Reply::RateLimited {
        retry_after_ms: Some(9_000),
    }]);
    let ax = Script::new(vec![ok()]);
    let cu = Script::new(vec![ok()]);
    // Candidates are given out of order; the official API is tried first, then accessibility.
    let cands = |auth: bool| {
        let _ = auth;
        [
            Candidate {
                name: "cu",
                access: Access::ComputerUse,
                transport: &cu,
            },
            Candidate {
                name: "ax",
                access: Access::Accessibility,
                transport: &ax,
            },
            Candidate {
                name: "api",
                access: Access::OfficialApi,
                transport: &api,
            },
        ]
    };
    let (data, served) = rt
        .call_with_fallback(&cands(false), "read", "x", false, 0)
        .unwrap();
    assert_eq!((data.as_str(), served), ("data", "ax"));
    assert_eq!((api.calls(), ax.calls(), cu.calls()), (1, 1, 0));
    // The rate-limited primary is skipped without a call while it waits.
    let ax2 = Script::new(vec![ok()]);
    let c2 = [
        Candidate {
            name: "api",
            access: Access::OfficialApi,
            transport: &api,
        },
        Candidate {
            name: "ax",
            access: Access::Accessibility,
            transport: &ax2,
        },
    ];
    assert_eq!(
        rt.call_with_fallback(&c2, "read", "x", false, 1).unwrap().1,
        "ax"
    );
    assert_eq!(api.calls(), 1);
    // Computer use is never used unless it is authorized.
    let only_cu = [Candidate {
        name: "cu",
        access: Access::ComputerUse,
        transport: &cu,
    }];
    assert_eq!(
        code(rt.call_with_fallback(&only_cu, "read", "x", false, 2)),
        ErrorCode::CapabilityUnavailable
    );
    assert_eq!(cu.calls(), 0);
    assert_eq!(
        rt.call_with_fallback(&only_cu, "read", "x", true, 2)
            .unwrap()
            .1,
        "cu"
    );
    // A revoked connector stops the whole request: the next path is not tried behind the owner's back.
    rt.revoke("api").unwrap();
    let ax3 = Script::new(vec![ok()]);
    let c3 = [
        Candidate {
            name: "api",
            access: Access::OfficialApi,
            transport: &api,
        },
        Candidate {
            name: "ax",
            access: Access::Accessibility,
            transport: &ax3,
        },
    ];
    assert_eq!(
        code(rt.call_with_fallback(&c3, "read", "x", false, 3)),
        ErrorCode::PermissionDenied
    );
    assert_eq!(ax3.calls(), 0);
    // Nothing to try is an invalid request.
    assert_eq!(
        code(rt.call_with_fallback(&[], "read", "x", false, 3)),
        ErrorCode::InvalidArgument
    );
}

/// While the probe is out, a second request for the same service waits instead of piling on.
struct Reentrant<'a> {
    rt: &'a Runtime<'a>,
    inner: RefCell<Option<ErrorCode>>,
}
impl Transport for Reentrant<'_> {
    fn call(&self, _c: &[u8], _r: &str) -> Reply {
        let nested = Script::new(vec![ok()]);
        let r = self.rt.call("cal", "read", "x", &nested, 1_000_000);
        *self.inner.borrow_mut() = r.err().map(|e| e.code);
        assert_eq!(
            nested.calls(),
            0,
            "the nested call must not reach the service"
        );
        ok()
    }
    fn refresh(&self, _c: &[u8]) -> Result<Vec<u8>, String> {
        Err("none".into())
    }
}

#[test]
fn only_one_probe_is_out_at_a_time_after_the_cooldown() {
    let (s, k) = setup("probe");
    let pol = Policy::default();
    let rt = Runtime::new(&s, &k, pol);
    let bad = Script::new(vec![]);
    for i in 0..5 {
        let _ = rt.call("cal", "read", "x", &bad, i);
    }
    let t = Reentrant {
        rt: &rt,
        inner: RefCell::new(None),
    };
    assert_eq!(rt.call("cal", "read", "x", &t, 1_000_000).unwrap(), "data");
    assert_eq!(*t.inner.borrow(), Some(ErrorCode::ResourceExhausted));
    assert_eq!(
        rt.health("cal", 1_000_001).unwrap().circuit,
        Circuit::Closed
    );
}

#[test]
fn backoff_is_capped_a_stale_retry_hint_is_dropped_and_a_rate_limited_probe_closes_the_circuit() {
    let (s, k) = setup("caps");
    let pol = Policy::default();
    let rt = Runtime::new(&s, &k, pol);
    // 1, 2, 4, 8, 16, 32 s, then the 60 s cap (not 64 s) and it stays there.
    let t = Script::new(
        (0..9)
            .map(|_| Reply::RateLimited {
                retry_after_ms: None,
            })
            .collect(),
    );
    let (mut now, mut waits) = (0_i64, vec![]);
    for _ in 0..9 {
        let _ = rt.call("cal", "read", "x", &t, now);
        let nb = rt.health("cal", now).unwrap().retry_not_before_ms.unwrap();
        waits.push(nb - now);
        now = nb;
    }
    assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60].map(|s| s * 1_000));
    // Once the time has passed the hint is gone from the health report.
    assert_eq!(rt.health("cal", now).unwrap().retry_not_before_ms, None);
    // A probe that is rate limited proves the service is up: the circuit closes.
    let (s2, k2) = setup("probe429");
    let rt2 = Runtime::new(&s2, &k2, pol);
    let bad = Script::new(vec![]);
    for i in 0..5 {
        let _ = rt2.call("cal", "read", "x", &bad, i);
    }
    let at = pol.cooldown_ms as i64 + 10;
    let p = Script::new(vec![Reply::RateLimited {
        retry_after_ms: Some(1_000),
    }]);
    assert_eq!(
        code(rt2.call("cal", "read", "x", &p, at)),
        ErrorCode::ResourceExhausted
    );
    let h = rt2.health("cal", at).unwrap();
    assert_eq!((h.circuit, h.failures), (Circuit::Closed, 0));
}

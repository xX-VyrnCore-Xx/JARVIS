//! Gmail and Calendar, read only (M10). Real core and database; Google itself is a recorded fixture and
//! the "browser" is a test double that answers the local listener, so nothing reaches the network.
use jarvis_core::google::Opener;
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_gateway::transport::{FixtureTransport, Step};
use jarvis_privacy::keystore::{KeyStore, MemoryKeyStore};
use std::io::Write;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jgo-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(tag: &str) -> Arc<Core> {
    let mut c = CoreConfig::new(&tmp(tag), Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

#[derive(Clone, Copy)]
enum Answer {
    Approve,
    Deny,
    WrongState,
    Nothing,
}

/// Stands in for the owner's browser: reads the sign-in address and calls back like Google would.
struct Browser {
    how: Answer,
    urls: Mutex<Vec<String>>,
}

fn param(url: &str, k: &str) -> String {
    let q = url.split_once('?').unwrap().1;
    let v = q
        .split('&')
        .find_map(|p| p.strip_prefix(&format!("{k}=")))
        .unwrap_or("");
    let b = v.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&v[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

impl Opener for Browser {
    fn open(&self, url: &str) -> bool {
        self.urls.lock().unwrap().push(url.to_string());
        let how = self.how;
        let redirect = param(url, "redirect_uri");
        let state = param(url, "state");
        std::thread::spawn(move || {
            let query = match how {
                Answer::Approve => format!("code=4%2Fsynthetic-code&state={state}"),
                Answer::Deny => format!("error=access_denied&state={state}"),
                Answer::WrongState => "code=4%2Fsynthetic-code&state=not-the-state".to_string(),
                Answer::Nothing => return,
            };
            let addr = redirect
                .trim_start_matches("http://")
                .split('/')
                .next()
                .unwrap()
                .to_string();
            let mut s = TcpStream::connect(addr).unwrap();
            write!(
                s,
                "GET /callback?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
            )
            .unwrap();
        });
        true
    }
}

struct Rig {
    core: Arc<Core>,
    keys: Arc<MemoryKeyStore>,
    fixture: Arc<FixtureTransport>,
    browser: Arc<Browser>,
}

fn rig(tag: &str, how: Answer, with_client: bool) -> Rig {
    let core = start(tag);
    let keys = Arc::new(MemoryKeyStore::default());
    core.attach_credentials(keys.clone());
    if with_client {
        keys.put(
            "connector:google-client-id",
            b"synthetic-client.apps.example",
        )
        .unwrap();
        keys.put(
            "connector:google-client-secret",
            b"synthetic-client-secret-77",
        )
        .unwrap();
    }
    let fixture = Arc::new(FixtureTransport::default());
    let browser = Arc::new(Browser {
        how,
        urls: Mutex::new(Vec::new()),
    });
    core.attach_google(fixture.clone(), browser.clone());
    Rig {
        core,
        keys,
        fixture,
        browser,
    }
}

fn settle(core: &Core, service: &str) -> String {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let v = core.google_view().unwrap();
        let s = v["services"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["service"] == service)
            .unwrap()
            .clone();
        if let Some(t) = s["state"].as_str().filter(|t| *t != "waiting") {
            return t.to_string();
        }
        assert!(Instant::now() < until, "the sign-in never finished");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn ok(body: &str) -> Step {
    Step::Respond {
        status: 200,
        body: body.into(),
    }
}

#[test]
fn signing_in_asks_for_one_read_scope_with_pkce_and_stores_the_token_only_in_the_keychain() {
    let r = rig("signin", Answer::Approve, true);
    r.fixture.push(
        "oauth2.googleapis.com/token",
        ok(r#"{"refresh_token":"synthetic-refresh-token-123","access_token":"x"}"#),
    );
    let reply = r.core.google_begin("calendar").unwrap().to_string();
    assert_eq!(settle(&r.core, "calendar"), "connected");

    // The address that was opened: Google's host, the read scope only, PKCE, a state, a loopback redirect.
    let url = r.browser.urls.lock().unwrap()[0].clone();
    assert!(url.starts_with("https://accounts.google.com/"));
    assert_eq!(
        param(&url, "scope"),
        "https://www.googleapis.com/auth/calendar.readonly"
    );
    assert_eq!(param(&url, "code_challenge_method"), "S256");
    assert_eq!(param(&url, "code_challenge").len(), 43);
    assert!(param(&url, "redirect_uri").starts_with("http://127.0.0.1:"));
    assert!(param(&url, "state").len() >= 32);

    // The exchange carries the verifier whose hash was the challenge, and nothing else is contacted.
    let ex = &r.fixture.requests("oauth2.googleapis.com/token")[0];
    assert_eq!(ex.method, "POST");
    assert!(
        ex.body.contains("grant_type=authorization_code") && ex.body.contains("code_verifier=")
    );
    assert_eq!(r.fixture.total_calls(), 1);

    // The token is in the Keychain slot of that service and in no reply.
    assert_eq!(
        r.keys.get("connector:google-calendar").unwrap(),
        b"synthetic-refresh-token-123"
    );
    let view = r.core.google_view().unwrap().to_string();
    let creds = r.core.credentials_view().unwrap().to_string();
    for body in [&reply, &view, &creds] {
        assert!(
            !body.contains("synthetic-refresh-token") && !body.contains("synthetic-client-secret"),
            "{body}"
        );
        assert!(
            !body.contains("accounts.google.com"),
            "the address stays in the core"
        );
    }
    assert_eq!(
        r.core.google_view().unwrap()["services"][0]["connected"],
        false,
        "gmail was not signed in"
    );

    // Disconnecting removes the token.
    r.core.google_disconnect("calendar").unwrap();
    assert!(r.keys.get("connector:google-calendar").is_err());
    assert!(r.core.google_disconnect("drive").is_err());
    r.core.shutdown();
}

#[test]
fn a_refusal_a_wrong_state_or_a_missing_client_connects_nothing() {
    for (tag, how, words) in [
        ("deny", Answer::Deny, "sign-in was cancelled"),
        (
            "wrong",
            Answer::WrongState,
            "the sign-in answer was not valid",
        ),
    ] {
        let r = rig(tag, how, true);
        r.core.google_begin("gmail").unwrap();
        assert_eq!(settle(&r.core, "gmail"), words);
        assert!(r.keys.get("connector:gmail").is_err());
        assert_eq!(r.fixture.total_calls(), 0, "no code, so no exchange");
        r.core.shutdown();
    }

    // No client saved: refused before any browser or listener.
    let r = rig("noclient", Answer::Approve, false);
    assert!(r.core.google_begin("gmail").is_err());
    assert!(r.browser.urls.lock().unwrap().is_empty());
    // An unknown service is refused too.
    assert!(r.core.google_begin("drive").is_err());

    // Google refusing the exchange leaves nothing saved and says nothing about why.
    let r2 = rig("refused", Answer::Approve, true);
    r2.fixture.push(
        "oauth2.googleapis.com/token",
        Step::Respond {
            status: 400,
            body: r#"{"error":"invalid_grant","secret":"LEAK-ME"}"#.into(),
        },
    );
    r2.core.google_begin("gmail").unwrap();
    let w = settle(&r2.core, "gmail");
    assert!(w.contains("sign in again") && !w.contains("LEAK-ME"), "{w}");
    assert!(r2.keys.get("connector:gmail").is_err());

    // Only one sign-in waits at a time.
    let r3 = rig("one", Answer::Nothing, true);
    r3.core.google_begin("gmail").unwrap();
    assert!(r3.core.google_begin("calendar").is_err());
    for r in [r, r2, r3] {
        r.core.shutdown();
    }
}

#[test]
fn reads_keep_few_fields_never_ask_for_a_body_and_are_limited() {
    let r = rig("reads", Answer::Nothing, true);
    // Not connected: refused and nothing leaves.
    assert!(r.core.google_calendar().is_err());
    assert!(r.core.google_gmail().is_err());
    assert_eq!(r.fixture.total_calls(), 0);

    r.keys
        .put("connector:google-calendar", b"synthetic-refresh-cal-1")
        .unwrap();
    r.keys
        .put("connector:gmail", b"synthetic-refresh-mail-1")
        .unwrap();
    r.fixture.push(
        "oauth2.googleapis.com/token",
        ok(r#"{"access_token":"synthetic-access-1"}"#),
    );
    r.fixture.push("calendar/v3/calendars/primary/events", ok(r#"{"items":[
        {"summary":"Dentist\u0007<img src=x>","start":{"dateTime":"2026-12-06T10:00:00+01:00"},"attendees":[{"email":"SECRET@x.y"}],"description":"PRIVATE-NOTES"},
        {"summary":"Holiday","start":{"date":"2026-12-25"}}]}"#));
    let v = r.core.google_calendar().unwrap();
    assert_eq!(v["untrusted"], true);
    assert_eq!(v["events"].as_array().unwrap().len(), 2);
    assert_eq!(v["events"][0]["title"], "Dentist <img src=x>");
    assert_eq!(v["events"][1]["start"], "2026-12-25");
    let body = v.to_string();
    assert!(
        !body.contains("SECRET") && !body.contains("PRIVATE-NOTES") && !body.contains("synthetic-"),
        "{body}"
    );
    let req = &r.fixture.requests("calendar/v3")[0];
    assert!(req
        .headers
        .iter()
        .any(|(k, val)| k == "Authorization" && val == "Bearer synthetic-access-1"));
    assert!(req.url.contains("timeMin=20"));
    assert!(r.fixture.requests("oauth2.googleapis.com/token")[0]
        .body
        .contains("grant_type=refresh_token"));

    // A second ask right away is slowed down, and Google is not called.
    let before = r.fixture.total_calls();
    assert!(r.core.google_gmail().is_err());
    assert_eq!(r.fixture.total_calls(), before);
    std::thread::sleep(Duration::from_millis(2_100));

    r.fixture.push(
        "oauth2.googleapis.com/token",
        ok(r#"{"access_token":"synthetic-access-2"}"#),
    );
    r.fixture
        .push("/labels/INBOX", ok(r#"{"messagesUnread":3}"#));
    r.fixture.push(
        "/messages?maxResults",
        ok(r#"{"messages":[{"id":"m1"},{"id":"../evil"},{"id":"m2"}]}"#),
    );
    r.fixture.push("/messages/m1", ok(r#"{"snippet":"BODY-TEXT","payload":{"headers":[{"name":"From","value":"Ann <ann@example.org>"},{"name":"Subject","value":"Hello"},{"name":"To","value":"me@x.y"}]}}"#));
    r.fixture.push(
        "/messages/m2",
        ok(r#"{"payload":{"headers":[{"name":"subject","value":"Second"}]}}"#),
    );
    let v = r.core.google_gmail().unwrap();
    assert_eq!(v["unread"], 3);
    let m = v["messages"].as_array().unwrap();
    assert_eq!(
        m.len(),
        2,
        "an id that is not plain letters and digits is skipped"
    );
    assert_eq!(
        (m[0]["from"].as_str(), m[0]["subject"].as_str()),
        (Some("Ann <ann@example.org>"), Some("Hello"))
    );
    assert_eq!(m[1]["subject"], "Second");
    let body = v.to_string();
    assert!(
        !body.contains("BODY-TEXT") && !body.contains("me@x.y"),
        "{body}"
    );
    for q in r.fixture.requests("/messages/m1") {
        assert!(
            q.url.contains("format=metadata"),
            "mail bodies are never requested: {}",
            q.url
        );
    }
    assert_eq!(r.fixture.calls("/messages/../evil"), 0);
    r.core.shutdown();
}

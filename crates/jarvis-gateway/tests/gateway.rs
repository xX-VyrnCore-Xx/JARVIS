//! Routing, failover and privacy through the whole gateway (REQ-AI-GATEWAY-001/002, REQ-PRIVACY-001).
//! No test touches the network: every provider call is answered by a recorded synthetic fixture.

mod support;

use jarvis_contracts::ErrorCode;
use jarvis_gateway::adapter::Cancel;
use jarvis_gateway::gateway::{Options, StoreSink};
use jarvis_gateway::router::Reject;
use jarvis_gateway::transport::{Step, TransportError};
use jarvis_gateway::types::{Chunk, GenRequest, Message, Modality, Needs, Role};
use support::*;

const OPENAI: &str = include_str!("fixtures/openai.json");
const OPENAI_SSE: &str = include_str!("fixtures/openai.sse");
const ANTHROPIC: &str = include_str!("fixtures/anthropic.json");
const ANTHROPIC_SSE: &str = include_str!("fixtures/anthropic.sse");
const ANTHROPIC_ERR_SSE: &str = include_str!("fixtures/anthropic_midstream_error.sse");
const GEMINI: &str = include_str!("fixtures/gemini.json");
const GEMINI_SSE: &str = include_str!("fixtures/gemini.sse");
const QUOTA: &str = include_str!("fixtures/quota_429.json");
const AUTH: &str = include_str!("fixtures/auth_401.json");

fn ok(api: &str, stream: bool) -> &'static str {
    match (api, stream) {
        ("anthropic", false) => ANTHROPIC,
        ("anthropic", true) => ANTHROPIC_SSE,
        ("gemini", false) => GEMINI,
        ("gemini", true) => GEMINI_SSE,
        (_, false) => OPENAI,
        (_, true) => OPENAI_SSE,
    }
}

fn respond(body: &str) -> Step {
    Step::Respond {
        status: 200,
        body: body.into(),
    }
}

fn http(status: u16, body: &str) -> Step {
    Step::Respond {
        status,
        body: body.into(),
    }
}

fn run(
    h: &Harness,
    req: &GenRequest,
    opts: &Options,
) -> Result<jarvis_gateway::gateway::Outcome, jarvis_contracts::JarvisError> {
    h.gw.generate(req, opts, &mut |_| {})
}

fn over(id: &str) -> Options {
    Options {
        override_provider: Some(id.into()),
        ..Options::default()
    }
}

#[test]
fn test_ai_gateway_001_every_adapter_works_against_its_fixture_with_normalized_usage_and_cost() {
    let h = harness(&config_text(None, true), true);
    for (id, api, host, _, _, price, _) in CLOUD {
        let mut req = GenRequest::text("Hello?");
        for stream in [false, true] {
            req.stream = stream;
            h.transport.push(host, respond(ok(api, stream)));
            let mut o = over(id);
            if price.is_none() {
                continue; // openrouter has no verified price: blocked until capped (tested separately)
            }
            o.cancel = Cancel::default();
            let mut chunks = 0;
            let out =
                h.gw.generate(&req, &o, &mut |_: &Chunk| chunks += 1)
                    .unwrap_or_else(|e| panic!("{id} stream={stream}: {e}"));
            assert_eq!(out.provider, id);
            assert_eq!(
                out.text,
                if stream {
                    "Hello there"
                } else {
                    "Hello from the synthetic fixture."
                },
                "{id} stream={stream}"
            );
            let u = out.usage.unwrap();
            assert_eq!(
                (u.input_tokens, u.output_tokens),
                (12, if stream { 2 } else { 7 }),
                "{id}"
            );
            let (pi, po) = price.unwrap();
            let expect = (u128::from(u.input_tokens) * u128::from(pi)
                + u128::from(u.output_tokens) * u128::from(po))
            .div_ceil(1_000_000) as u64;
            assert_eq!(
                out.cost.as_ref().map(|m| (m.micros, m.currency.as_str())),
                Some((expect, "EUR")),
                "{id}"
            );
            assert!(chunks > 0);
            assert_eq!(out.failovers, 0);
        }
        if price.is_some() {
            // The request that actually left: correct endpoint, this provider's key, model in the body.
            let sent = h.transport.requests(host);
            assert_eq!(sent.len(), 2, "{id}");
            let r = &sent[0];
            let key = key_of(id);
            let auth = r
                .headers
                .iter()
                .find(|(k, _)| {
                    matches!(k.as_str(), "authorization" | "x-api-key" | "x-goog-api-key")
                })
                .map(|(_, v)| v.clone())
                .unwrap();
            assert!(auth.contains(&key), "{id}: {auth}");
            assert!(!r.body.contains(&key), "{id}: key must not be in the body");
            assert!(
                r.body.contains(&format!("m-{id}")) || api == "gemini",
                "{id}"
            );
            assert!(
                r.url.starts_with(&format!("https://{host}")),
                "{id}: {}",
                r.url
            );
            for (other, ..) in CLOUD {
                if other != id {
                    assert!(
                        !format!("{:?}", r.headers).contains(&key_of(other)),
                        "{id} sent {other}'s key"
                    );
                }
            }
        }
    }
    // The local runtime answers through the same contract.
    let out = run(&h, &GenRequest::text("hi there"), &over("local-a")).unwrap();
    assert!(out.text.starts_with("local[local-a]: hi there") && out.cost.is_none());
}

#[test]
fn test_ai_gateway_001_outage_fails_over_to_the_next_compatible_provider_with_bounded_retry() {
    let h = harness(&config_text(Some(&["anthropic", "openai"]), true), true);
    h.transport.always("anthropic.test", http(503, ""));
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &GenRequest::text("Hello?"), &Options::default()).unwrap();
    assert_eq!(out.provider, "openai");
    assert_eq!(
        (out.attempts, out.failovers),
        (3, 1),
        "anthropic tried twice (bounded), then openai once"
    );
    assert_eq!(h.transport.calls("anthropic.test"), 2);
    assert_eq!(
        h.sleeper.slept.lock().unwrap().as_slice(),
        [100],
        "one backoff between the two attempts"
    );
    // Everything down: the error lists what was tried; nothing is invented.
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    h.transport.always("anthropic.test", http(500, ""));
    h.transport
        .always("openai.test", Step::Fail(TransportError::Timeout));
    let e = run(&h, &GenRequest::text("Hello?"), &Options::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    assert!(
        e.message.contains("all eligible providers failed"),
        "{}",
        e.message
    );
    // A local provider is a safe last resort when the clouds are down.
    let h = harness(&config_text(Some(&["anthropic"]), true), true);
    h.transport
        .always("anthropic.test", Step::Fail(TransportError::Connect));
    assert_eq!(
        run(&h, &GenRequest::text("Hello?"), &Options::default())
            .unwrap()
            .provider,
        "local-a"
    );
}

#[test]
fn incompatible_providers_are_skipped_before_any_call() {
    let h = harness(&config_text(None, true), true);
    let mut req = GenRequest::text("describe this image");
    req.needs = Needs {
        modalities: [Modality::Text, Modality::Image].into(),
        tools: true,
        min_context_tokens: 50_000,
    };
    // Only image-capable, tool-capable, large-context providers remain; local and text-only ones are rejected.
    h.transport.push("anthropic.test", respond(ANTHROPIC));
    let out = run(&h, &req, &Options::default()).unwrap();
    assert_eq!(out.provider, "anthropic");
    let rej = |id| out.decision.rejection(id);
    assert_eq!(rej("local-a"), Some(Reject::MissingModality));
    assert_eq!(rej("nim"), Some(Reject::MissingModality));
    assert_eq!(rej("compat"), Some(Reject::MissingModality));
    let mut tools_only = GenRequest::text("x");
    tools_only.needs.tools = true;
    let out = {
        h.transport.push("anthropic.test", respond(ANTHROPIC));
        run(&h, &tools_only, &Options::default()).unwrap()
    };
    assert_eq!(out.decision.rejection("compat"), Some(Reject::NoTools));
    assert_eq!(out.decision.rejection("local-a"), Some(Reject::NoTools));
    let mut huge = GenRequest::text("x");
    huge.needs.min_context_tokens = 500_000;
    assert_eq!(
        run(&h, &huge, &Options::default()).unwrap_err().code,
        ErrorCode::CapabilityUnavailable
    );
    assert_eq!(
        h.transport.calls("nim.test")
            + h.transport.calls("compat.test")
            + h.transport.calls("mistral.test"),
        0
    );
}

#[test]
fn test_ai_gateway_002_circuit_breaker_fails_fast_then_recovers_through_one_trial() {
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    h.transport.always("anthropic.test", http(500, ""));
    for _ in 0..3 {
        h.transport.push("openai.test", respond(OPENAI));
        assert_eq!(
            run(&h, &GenRequest::text("q"), &Options::default())
                .unwrap()
                .provider,
            "openai"
        );
    }
    assert_eq!(
        h.gw.registry.breaker_state("anthropic"),
        "open",
        "three failed requests open the circuit"
    );
    let before = h.transport.calls("anthropic.test");
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &GenRequest::text("q"), &Options::default()).unwrap();
    assert_eq!(
        out.decision.rejection("anthropic"),
        Some(Reject::CircuitOpen)
    );
    assert_eq!(
        h.transport.calls("anthropic.test"),
        before,
        "an open circuit is not called"
    );
    // After the cooldown a single trial goes through; success closes the circuit.
    h.clock
        .0
        .fetch_add(30_001, std::sync::atomic::Ordering::SeqCst);
    h.transport.always("anthropic.test", respond(ANTHROPIC));
    let out = run(&h, &GenRequest::text("q"), &Options::default()).unwrap();
    assert_eq!(out.provider, "anthropic");
    assert_eq!(h.gw.registry.breaker_state("anthropic"), "closed");
}

#[test]
fn test_ai_gateway_002_exhausted_quota_excludes_the_provider_until_the_window_passes() {
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    h.transport.push("anthropic.test", http(429, QUOTA));
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &GenRequest::text("q"), &Options::default()).unwrap();
    assert_eq!((out.provider.as_str(), out.failovers), ("openai", 1));
    assert_eq!(
        h.transport.calls("anthropic.test"),
        1,
        "quota exhaustion is not retried"
    );
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &GenRequest::text("q"), &Options::default()).unwrap();
    assert_eq!(
        out.decision.rejection("anthropic"),
        Some(Reject::QuotaExhausted)
    );
    assert_eq!(
        h.transport.calls("anthropic.test"),
        1,
        "an exhausted provider is excluded, not called"
    );
    h.clock
        .0
        .fetch_add(61_000, std::sync::atomic::Ordering::SeqCst);
    h.transport.push("anthropic.test", respond(ANTHROPIC));
    assert_eq!(
        run(&h, &GenRequest::text("q"), &Options::default())
            .unwrap()
            .provider,
        "anthropic"
    );
}

#[test]
fn test_ai_gateway_002_budget_verdicts_exclude_providers() {
    let h = harness(
        &config_text(Some(&["anthropic", "openai", "openrouter"]), false),
        true,
    );
    h.budget
        .exhausted
        .lock()
        .unwrap()
        .insert("anthropic".into());
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &GenRequest::text("q"), &Options::default()).unwrap();
    assert_eq!(out.provider, "openai");
    assert_eq!(
        out.decision.rejection("anthropic"),
        Some(Reject::BudgetExhausted)
    );
    assert_eq!(
        out.decision.rejection("openrouter"),
        Some(Reject::UnknownPrice),
        "a provider without a verified price is blocked"
    );
    assert_eq!(
        h.transport.calls("anthropic.test") + h.transport.calls("openrouter.test"),
        0
    );
    // Only an explicit owner cap makes an unpriced provider usable.
    let mut h = harness(&config_text(Some(&["openrouter"]), false), true);
    let e = run(&h, &GenRequest::text("q"), &Options::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    h.budget = std::sync::Arc::new(jarvis_gateway::router::StaticBudget {
        exhausted: Default::default(),
        capped: ["openrouter".to_string()].into(),
    });
    h.gw.budget = h.budget.clone();
    h.transport.push("openrouter.test", respond(OPENAI));
    assert_eq!(
        run(&h, &GenRequest::text("q"), &Options::default())
            .unwrap()
            .provider,
        "openrouter"
    );
}

#[test]
fn test_ai_gateway_002_sensitive_context_stays_local_even_when_a_cloud_provider_is_forced() {
    let h = harness(&config_text(None, true), true);
    let secret = format!("my vault code is {CANARY}");
    let out = run(&h, &GenRequest::text(&secret), &Options::default()).unwrap();
    assert_eq!(
        out.provider, "local-a",
        "restricted context routes to the local provider"
    );
    assert!(
        out.text.contains(CANARY) || out.text.starts_with("local["),
        "local sees it, cloud never does"
    );
    for (id, ..) in CLOUD {
        assert_eq!(
            out.decision.rejection(id),
            Some(Reject::PrivacyRestricted),
            "{id}"
        );
    }
    assert_eq!(h.transport.total_calls(), 0, "no byte reached any provider");
    assert!(h.transfers.0.lock().unwrap().is_empty());
    // A user override cannot bypass the policy: it is refused, not rerouted, and nothing is sent.
    for id in ["anthropic", "openai"] {
        let e = run(&h, &GenRequest::text(&secret), &over(id)).unwrap_err();
        assert_eq!(e.code, ErrorCode::PermissionDenied, "{id}");
        assert!(!e.message.contains(CANARY));
    }
    assert_eq!(h.transport.total_calls(), 0);
    // With no local provider at all the request cannot be served: unavailable, still no call.
    let h = harness(&config_text(None, false), true);
    let e = run(&h, &GenRequest::text(&secret), &Options::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    assert_eq!(h.transport.total_calls(), 0);
    // A restricted system prompt or an Authorization-shaped secret is treated the same way.
    let aws = format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP");
    let mut with_system = GenRequest::text("hello");
    with_system
        .messages
        .insert(0, Message::new(Role::System, &format!("use {aws}")));
    assert!(run(&h, &with_system, &Options::default()).is_err());
    assert_eq!(h.transport.total_calls(), 0);
}

#[test]
fn test_privacy_001_provider_policy_decides_confidential_data_and_redacts_what_leaves() {
    let h = harness(&config_text(Some(&["anthropic", "openai"]), true), true);
    let req = GenRequest::text("please mail ann@example.org about the invoice");
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &req, &Options::default()).unwrap();
    // anthropic is configured `confidential = deny`, openai `redact`; local also qualifies.
    assert_eq!(
        out.decision.rejection("anthropic"),
        Some(Reject::PrivacyConfidential)
    );
    if out.provider == "openai" {
        let sent = h.transport.requests("openai.test");
        assert!(
            !sent[0].body.contains("ann@example.org")
                && sent[0].body.contains("[REDACTED:email address]"),
            "{}",
            sent[0].body
        );
        let rec = h.transfers.0.lock().unwrap().clone();
        assert_eq!(
            (rec[0].destination.as_str(), rec[0].redactions >= 1),
            ("cloud:openai", true)
        );
    }
    // Forcing the redacting provider works and redacts; forcing the denying one is refused.
    h.transport.push("openai.test", respond(OPENAI));
    run(&h, &req, &over("openai")).unwrap();
    let last = h.transport.requests("openai.test").pop().unwrap();
    assert!(!last.body.contains("ann@example.org"));
    assert_eq!(
        run(&h, &req, &over("anthropic")).unwrap_err().code,
        ErrorCode::PermissionDenied
    );
    // Restricted history is withheld from an otherwise allowed cloud request.
    let mut req = GenRequest::text("what is 2+2?");
    req.messages
        .insert(0, Message::new(Role::User, &format!("remember {CANARY}")));
    req.messages.insert(1, Message::new(Role::Assistant, "ok"));
    h.transport.push("openai.test", respond(OPENAI));
    run(&h, &req, &over("openai")).unwrap();
    let last = h.transport.requests("openai.test").pop().unwrap();
    assert!(
        !last.body.contains(CANARY) && last.body.contains("withheld"),
        "{}",
        last.body
    );
}

#[test]
fn test_privacy_001_transfer_records_are_persisted_without_payload_or_credentials() {
    let mut h = harness(&config_text(Some(&["openai"]), true), true);
    let (store, sink) = store_sink("xfer");
    h.gw.transfers = std::sync::Arc::new(StoreSink(store.clone()));
    drop(sink);
    h.transport.push("openai.test", respond(OPENAI));
    run(
        &h,
        &GenRequest::text("write to ann@example.org"),
        &over("openai"),
    )
    .unwrap();
    let (dest, class, red): (String, String, i64) = store
        .read(|c| {
            c.query_row(
                "SELECT destination, class, redactions FROM transfers",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
        })
        .unwrap();
    assert_eq!(
        (dest.as_str(), class.as_str(), red),
        ("cloud:openai", "confidential", 1)
    );
    let raw = std::fs::read(store.path()).unwrap();
    for needle in ["ann@example.org", &key_of("openai")] {
        assert!(
            !raw.windows(needle.len()).any(|w| w == needle.as_bytes()),
            "{needle} leaked into the database"
        );
    }
    // A local-only call records nothing.
    run(&h, &GenRequest::text("local please"), &over("local-a")).unwrap();
    let n: i64 = store
        .read(|c| c.query_row("SELECT COUNT(*) FROM transfers", [], |r| r.get(0)))
        .unwrap();
    assert_eq!(n, 1);
}

#[test]
fn cloud_off_disabled_and_unconfigured_providers_are_never_called() {
    let h = harness(&config_text(None, true), false);
    let out = run(&h, &GenRequest::text("hi"), &Options::default()).unwrap();
    assert_eq!(out.provider, "local-a");
    for (id, ..) in CLOUD {
        assert_eq!(out.decision.rejection(id), Some(Reject::CloudOff), "{id}");
    }
    assert_eq!(
        run(&h, &GenRequest::text("hi"), &over("anthropic"))
            .unwrap_err()
            .code,
        ErrorCode::PermissionDenied
    );
    // No credential: the provider is excluded up front, not called and failed.
    let h = harness(&config_text(Some(&["anthropic", "openai"]), true), true);
    h.keys_remove("anthropic");
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &GenRequest::text("hi"), &Options::default()).unwrap();
    assert_eq!(
        out.decision.rejection("anthropic"),
        Some(Reject::NotConfigured)
    );
    assert_eq!(h.transport.calls("anthropic.test"), 0);
}

#[test]
fn auth_failure_trips_the_breaker_and_fails_over_but_a_bad_request_does_not() {
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    h.transport.push("anthropic.test", http(401, AUTH));
    h.transport.push("openai.test", respond(OPENAI));
    let out = run(&h, &GenRequest::text("hi"), &Options::default()).unwrap();
    assert_eq!(
        (
            out.provider.as_str(),
            h.gw.registry.breaker_state("anthropic")
        ),
        ("openai", "open")
    );
    assert_eq!(
        h.transport.calls("anthropic.test"),
        1,
        "a rejected credential is not retried"
    );
    // A malformed-request error is the request's fault: it is returned, not tried elsewhere.
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    h.transport.push("anthropic.test", http(400, "{}"));
    let e = run(&h, &GenRequest::text("hi"), &Options::default()).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert_eq!(
        h.transport.calls("openai.test"),
        0,
        "a prompt rejected by one provider is not forwarded to another"
    );
}

#[test]
fn failover_only_happens_before_output_reaches_the_caller() {
    // Failure after partial output: reported, never continued elsewhere.
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    let mut req = GenRequest::text("stream please");
    req.stream = true;
    h.transport
        .push("anthropic.test", respond(ANTHROPIC_ERR_SSE));
    let mut got = String::new();
    let e =
        h.gw.generate(&req, &Options::default(), &mut |c: &Chunk| {
            got.push_str(&c.text)
        })
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    assert_eq!(got, "Hel", "what arrived stays delivered");
    assert_eq!(
        h.transport.calls("openai.test"),
        0,
        "no splicing of two providers' output"
    );
    // A stream that fails before any chunk is safe to fail over.
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    h.transport.push("anthropic.test", respond("event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n\n"));
    h.transport.push("anthropic.test", respond("event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n\n"));
    h.transport.push("openai.test", respond(OPENAI_SSE));
    let out = run(&h, &req, &Options::default()).unwrap();
    assert_eq!(
        (out.provider.as_str(), out.text.as_str()),
        ("openai", "Hello there")
    );
}

#[test]
fn cancellation_and_deadlines_are_honoured() {
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    let o = Options::default();
    o.cancel.cancel();
    assert_eq!(
        run(&h, &GenRequest::text("hi"), &o).unwrap_err().code,
        ErrorCode::InvalidArgument
    );
    assert_eq!(h.transport.total_calls(), 0);
    let now = h.clock.0.load(std::sync::atomic::Ordering::SeqCst);
    let expired = Options {
        deadline_ms: Some(now),
        ..Options::default()
    };
    assert_eq!(
        run(&h, &GenRequest::text("hi"), &expired).unwrap_err().code,
        ErrorCode::DeadlineExceeded
    );
    assert_eq!(h.transport.total_calls(), 0);
    // A retry whose backoff would overrun the deadline stops instead of sleeping past it.
    h.transport.always("anthropic.test", http(503, ""));
    let tight = Options {
        deadline_ms: Some(now + 50),
        ..Options::default()
    };
    assert_eq!(
        run(&h, &GenRequest::text("hi"), &tight).unwrap_err().code,
        ErrorCode::DeadlineExceeded
    );
    assert_eq!(h.transport.calls("anthropic.test"), 1);
}

#[test]
fn selection_logs_explain_every_candidate_without_prompts_or_keys() {
    let h = harness(&config_text(None, true), true);
    h.transport.push("anthropic.test", respond(ANTHROPIC));
    run(
        &h,
        &GenRequest::text(&format!("a secret {CANARY} and ann@example.org")),
        &Options::default(),
    )
    .unwrap();
    h.transport.push("anthropic.test", respond(ANTHROPIC));
    run(&h, &GenRequest::text("plain question"), &over("anthropic")).unwrap();
    let log = h.log.0.lock().unwrap().join("\n");
    assert!(
        log.contains("route class=restricted")
            && log.contains("anthropic=rejected(PrivacyRestricted)")
            && log.contains("local-a=ok("),
        "{log}"
    );
    assert!(log.contains("openrouter=rejected(NotOverride)"));
    assert!(
        !log.contains(CANARY) && !log.contains("ann@example.org"),
        "no prompt content in logs"
    );
    for (id, ..) in CLOUD {
        assert!(!log.contains(&key_of(id)), "{id} key in logs");
    }
}

#[test]
fn scoring_is_deterministic_and_follows_the_weights() {
    use jarvis_gateway::router::{decide, RouteInput, Weights};
    let h = harness(
        &config_text(Some(&["anthropic", "openai", "groq"]), false),
        true,
    );
    let req = GenRequest::text("hello");
    let now = h.clock.0.load(std::sync::atomic::Ordering::SeqCst);
    let rank = |w: Weights| {
        let d = decide(
            &h.gw.registry,
            &w,
            &RouteInput {
                req: &req,
                classifier: h.gw.egress.classifier(),
                budget: h.gw.budget.as_ref(),
                agent: "",
                task_id: "",
                override_provider: None,
                cloud_enabled: true,
                now,
            },
        );
        d.ranked().iter().map(|s| s.to_string()).collect::<Vec<_>>()
    };
    let default = rank(Weights::default());
    assert!(
        (0..20).all(|_| rank(Weights::default()) == default),
        "same inputs, same ranking"
    );
    assert_eq!(
        rank(Weights {
            quality: 1.0,
            cost: 0.0,
            latency: 0.0
        }),
        ["anthropic", "openai", "groq"],
        "quality only: best evaluation first"
    );
    assert_eq!(
        rank(Weights {
            quality: 0.1,
            cost: 0.8,
            latency: 0.1
        })[0],
        "groq",
        "cost heavy: cheapest first"
    );
    assert_eq!(
        rank(Weights {
            quality: 0.0,
            cost: 0.0,
            latency: 1.0
        })[0],
        "groq",
        "latency only: fastest first"
    );
    // Equal scores break ties by provider id.
    let tie = rank(Weights {
        quality: 0.0,
        cost: 0.0,
        latency: 0.0,
    });
    assert_eq!(tie, ["anthropic", "groq", "openai"]);
}

#[test]
fn a_user_override_cannot_enable_a_disabled_or_unavailable_provider() {
    let text = config_text(Some(&["anthropic", "openai"]), true).replacen(
        "enabled = true",
        "enabled = false",
        2,
    );
    let h = harness(&text, true);
    // First two `enabled = true` after the local entry are flipped: local-a and anthropic are disabled here.
    let disabled =
        h.gw.registry
            .entries()
            .iter()
            .filter(|e| !e.info.enabled)
            .map(|e| e.info.id.clone())
            .collect::<Vec<_>>();
    assert_eq!(disabled.len(), 2, "{disabled:?}");
    for id in &disabled {
        let e = run(&h, &GenRequest::text("hi"), &over(id)).unwrap_err();
        assert_eq!(
            e.code,
            ErrorCode::PermissionDenied,
            "{id}: a disabled provider cannot be forced"
        );
    }
    assert_eq!(h.transport.total_calls(), 0);
    // A provider that is temporarily unavailable (circuit open) stays unavailable under an override.
    let h = harness(&config_text(Some(&["anthropic", "openai"]), false), true);
    h.transport.always("anthropic.test", http(500, ""));
    for _ in 0..3 {
        let _ = run(&h, &GenRequest::text("hi"), &over("anthropic"));
    }
    let calls = h.transport.calls("anthropic.test");
    let e = run(&h, &GenRequest::text("hi"), &over("anthropic")).unwrap_err();
    assert_eq!(e.code, ErrorCode::CapabilityUnavailable);
    assert_eq!(
        h.transport.calls("anthropic.test"),
        calls,
        "an override does not bypass the open circuit"
    );
}

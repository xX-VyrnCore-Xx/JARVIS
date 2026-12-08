//! Wire-format tests for the three codecs against synthetic recorded fixtures (REQ-AI-GATEWAY-001).

use jarvis_gateway::adapter::ErrKind;
use jarvis_gateway::codec::{auth_headers, build, map_status, parse_response, parse_stream, Api};
use jarvis_gateway::types::{GenRequest, Message, Role, Usage};
use serde_json::Value;

const OPENAI: &str = include_str!("fixtures/openai.json");
const OPENAI_SSE: &str = include_str!("fixtures/openai.sse");
const ANTHROPIC: &str = include_str!("fixtures/anthropic.json");
const ANTHROPIC_SSE: &str = include_str!("fixtures/anthropic.sse");
const ANTHROPIC_ERR_SSE: &str = include_str!("fixtures/anthropic_midstream_error.sse");
const GEMINI: &str = include_str!("fixtures/gemini.json");
const GEMINI_SSE: &str = include_str!("fixtures/gemini.sse");
const QUOTA: &str = include_str!("fixtures/quota_429.json");
const RATE: &str = include_str!("fixtures/rate_429.json");
const AUTH: &str = include_str!("fixtures/auth_401.json");

fn req(stream: bool) -> GenRequest {
    GenRequest {
        messages: vec![
            Message::new(Role::System, "be brief"),
            Message::new(Role::User, "first"),
            Message::new(Role::Assistant, "reply"),
            Message::new(Role::User, "now?"),
        ],
        max_output_tokens: 50,
        stream,
        needs: Default::default(),
    }
}

fn json(s: &str) -> Value {
    serde_json::from_str(s).unwrap()
}

#[test]
fn request_bodies_follow_each_providers_shape() {
    let (path, body) = build(Api::OpenAi, "m1", &req(false));
    let v = json(&body);
    assert_eq!(path, "/chat/completions");
    assert_eq!(
        (
            v["model"].as_str(),
            v["max_tokens"].as_u64(),
            v["stream"].as_bool()
        ),
        (Some("m1"), Some(50), Some(false))
    );
    assert_eq!(
        v["messages"][0],
        serde_json::json!({"role": "system", "content": "be brief"}),
        "OpenAI keeps system as a message"
    );
    assert_eq!(v["messages"].as_array().unwrap().len(), 4);
    assert!(
        json(&build(Api::OpenAi, "m1", &req(true)).1)["stream_options"]["include_usage"]
            .as_bool()
            .unwrap()
    );

    let (path, body) = build(Api::Anthropic, "m2", &req(true));
    let v = json(&body);
    assert_eq!(path, "/v1/messages");
    assert_eq!(v["system"], "be brief");
    assert_eq!(
        v["messages"].as_array().unwrap().len(),
        3,
        "system is separate for Anthropic"
    );
    assert_eq!(
        (v["messages"][1]["role"].as_str(), v["stream"].as_bool()),
        (Some("assistant"), Some(true))
    );

    let (path, body) = build(Api::Gemini, "m3", &req(false));
    let v = json(&body);
    assert_eq!(path, "/models/m3:generateContent");
    assert_eq!(v["systemInstruction"]["parts"][0]["text"], "be brief");
    assert_eq!(
        v["contents"][1]["role"], "model",
        "Gemini calls the assistant 'model'"
    );
    assert_eq!(v["generationConfig"]["maxOutputTokens"], 50);
    assert_eq!(
        build(Api::Gemini, "m3", &req(true)).0,
        "/models/m3:streamGenerateContent?alt=sse"
    );
    // No system prompt: the field is omitted rather than sent empty.
    let bare = GenRequest::text("hi");
    assert!(json(&build(Api::Anthropic, "m", &bare).1)
        .get("system")
        .is_none());
    assert!(json(&build(Api::Gemini, "m", &bare).1)
        .get("systemInstruction")
        .is_none());
}

#[test]
fn credentials_travel_only_in_each_providers_auth_header() {
    assert_eq!(
        auth_headers(Api::OpenAi, "K"),
        vec![("authorization".to_string(), "Bearer K".to_string())]
    );
    let a = auth_headers(Api::Anthropic, "K");
    assert!(
        a.contains(&("x-api-key".to_string(), "K".to_string()))
            && a.iter().any(|(k, _)| k == "anthropic-version")
    );
    assert_eq!(
        auth_headers(Api::Gemini, "K"),
        vec![("x-goog-api-key".to_string(), "K".to_string())]
    );
    for api in [Api::OpenAi, Api::Anthropic, Api::Gemini] {
        assert!(
            !build(api, "m", &req(false)).1.contains('K')
                || !build(api, "m", &req(false)).1.contains("\"K\""),
            "key must not appear in the body"
        );
    }
}

#[test]
fn non_streaming_responses_normalize_text_usage_and_finish() {
    for (api, body) in [
        (Api::OpenAi, OPENAI),
        (Api::Anthropic, ANTHROPIC),
        (Api::Gemini, GEMINI),
    ] {
        let c = parse_response(api, body).unwrap();
        assert_eq!(c.text, "Hello from the synthetic fixture.", "{api:?}");
        assert_eq!(
            c.usage,
            Some(Usage {
                input_tokens: 12,
                output_tokens: 7
            }),
            "{api:?}"
        );
        assert!(c.finish.is_some());
    }
    for (api, junk) in [
        (Api::OpenAi, "{}"),
        (Api::OpenAi, "not json"),
        (Api::Anthropic, "{\"content\":3}"),
        (Api::Gemini, "{\"candidates\":[]}"),
    ] {
        assert_eq!(
            parse_response(api, junk).unwrap_err().kind,
            ErrKind::Parse,
            "{api:?} {junk}"
        );
    }
}

#[test]
fn streams_yield_text_in_order_and_final_usage() {
    for (api, body) in [
        (Api::OpenAi, OPENAI_SSE),
        (Api::Anthropic, ANTHROPIC_SSE),
        (Api::Gemini, GEMINI_SSE),
    ] {
        let chunks: Vec<_> = parse_stream(api, body)
            .into_iter()
            .collect::<Result<_, _>>()
            .unwrap_or_else(|e| panic!("{api:?}: {e:?}"));
        let text: String = chunks.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(text, "Hello there", "{api:?}");
        let usage = chunks.iter().rev().find_map(|c| c.usage).unwrap();
        assert_eq!(
            (usage.input_tokens, usage.output_tokens),
            (12, 2),
            "{api:?}"
        );
        assert!(chunks.iter().any(|c| c.finish.is_some()), "{api:?}");
    }
}

#[test]
fn broken_streams_end_in_a_typed_error_after_whatever_arrived() {
    // Mid-stream provider error: the chunks before it are delivered, then a server error.
    let r = parse_stream(Api::Anthropic, ANTHROPIC_ERR_SSE);
    assert_eq!(r.iter().filter(|c| c.is_ok()).count(), 1);
    assert_eq!(
        r.last().unwrap().as_ref().unwrap_err().kind,
        ErrKind::Server
    );
    // Truncated streams (no terminator) end with a connection error, never as a silent success.
    for (api, body) in [
        (Api::OpenAi, OPENAI_SSE.replace("data: [DONE]", "")),
        (
            Api::Anthropic,
            ANTHROPIC_SSE.replace("message_stop", "ping"),
        ),
        (
            Api::Gemini,
            GEMINI_SSE.replace("\"finishReason\":\"STOP\"", "\"x\":1"),
        ),
    ] {
        let r = parse_stream(api, &body);
        assert_eq!(
            r.last().unwrap().as_ref().unwrap_err().kind,
            ErrKind::Connect,
            "{api:?}"
        );
    }
    assert_eq!(
        parse_stream(Api::OpenAi, "data: {not json}\n\n")
            .pop()
            .unwrap()
            .unwrap_err()
            .kind,
        ErrKind::Parse
    );
    assert!(
        parse_stream(Api::Gemini, "").last().unwrap().is_err(),
        "an empty stream is an error"
    );
}

#[test]
fn http_errors_map_to_retry_failover_or_fatal_and_never_echo_the_body() {
    assert_eq!(map_status(401, AUTH).kind, ErrKind::Auth);
    assert_eq!(map_status(403, "").kind, ErrKind::Auth);
    assert_eq!(map_status(429, QUOTA).kind, ErrKind::QuotaExhausted);
    assert_eq!(map_status(429, RATE).kind, ErrKind::RateLimited);
    for s in [500, 502, 503, 504, 529, 408] {
        assert_eq!(map_status(s, "").kind, ErrKind::Server, "{s}");
    }
    for s in [400, 404, 413, 422, 418] {
        assert_eq!(map_status(s, "").kind, ErrKind::BadRequest, "{s}");
    }
    assert_eq!(map_status(402, "").kind, ErrKind::QuotaExhausted);
    assert!(map_status(410, "").message.contains("410"));
    assert!(map_status(409, "SECRET-PROMPT-TEXT")
        .message
        .contains("409"));
    assert!(!map_status(409, "SECRET-PROMPT-TEXT")
        .message
        .contains("SECRET"));
    let echoed = map_status(400, "your prompt: SECRET-PROMPT-TEXT was rejected");
    assert!(!echoed.message.contains("SECRET-PROMPT-TEXT"));
    assert!(
        ErrKind::Server.retryable()
            && ErrKind::RateLimited.retryable()
            && !ErrKind::BadRequest.retryable()
    );
    assert!(
        ErrKind::QuotaExhausted.failover_ok()
            && ErrKind::Auth.failover_ok()
            && !ErrKind::BadRequest.failover_ok()
            && !ErrKind::Cancelled.failover_ok()
    );
}

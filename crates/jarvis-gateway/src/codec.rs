//! Provider wire formats: request bodies, response and stream parsing, error mapping. Written from
//! the providers' public API shapes; fixtures are synthetic and have not been checked against live
//! endpoints (no live calls are made by this repository without the owner's authorization).

use crate::adapter::{AdapterError, ErrKind};
use crate::sse;
use crate::types::{Chunk, GenRequest, Role, Usage};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Api {
    /// OpenAI chat completions; also NVIDIA NIM, Mistral, Groq, OpenRouter and compatible servers.
    OpenAi,
    Anthropic,
    Gemini,
}

impl Api {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "openai" => Self::OpenAi,
            "anthropic" => Self::Anthropic,
            "gemini" => Self::Gemini,
            _ => return None,
        })
    }
}

fn role(r: Role, assistant: &'static str) -> &'static str {
    match r {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => assistant,
    }
}

/// URL path suffix and JSON body for `req`.
pub fn build(api: Api, model: &str, req: &GenRequest) -> (String, String) {
    match api {
        Api::OpenAi => {
            let msgs: Vec<Value> = req
                .messages
                .iter()
                .map(|m| json!({"role": role(m.role, "assistant"), "content": m.text}))
                .collect();
            let mut body = json!({"model": model, "messages": msgs, "max_tokens": req.max_output_tokens, "stream": req.stream});
            if req.stream {
                body["stream_options"] = json!({"include_usage": true});
            }
            ("/chat/completions".into(), body.to_string())
        }
        Api::Anthropic => {
            let msgs: Vec<Value> = req
                .turns()
                .iter()
                .map(|m| json!({"role": role(m.role, "assistant"), "content": m.text}))
                .collect();
            let mut body = json!({"model": model, "max_tokens": req.max_output_tokens, "messages": msgs, "stream": req.stream});
            if !req.system().is_empty() {
                body["system"] = json!(req.system());
            }
            ("/v1/messages".into(), body.to_string())
        }
        Api::Gemini => {
            let contents: Vec<Value> = req
                .turns()
                .iter()
                .map(|m| json!({"role": role(m.role, "model"), "parts": [{"text": m.text}]}))
                .collect();
            let mut body = json!({"contents": contents, "generationConfig": {"maxOutputTokens": req.max_output_tokens}});
            if !req.system().is_empty() {
                body["systemInstruction"] = json!({"parts": [{"text": req.system()}]});
            }
            let op = if req.stream {
                "streamGenerateContent?alt=sse"
            } else {
                "generateContent"
            };
            (format!("/models/{model}:{op}"), body.to_string())
        }
    }
}

pub fn auth_headers(api: Api, key: &str) -> Vec<(String, String)> {
    match api {
        Api::OpenAi => vec![("authorization".into(), format!("Bearer {key}"))],
        Api::Anthropic => vec![
            ("x-api-key".into(), key.into()),
            ("anthropic-version".into(), "2023-06-01".into()),
        ],
        Api::Gemini => vec![("x-goog-api-key".into(), key.into())],
    }
}

fn parse_err(msg: &str) -> AdapterError {
    AdapterError::new(ErrKind::Parse, msg)
}

fn u(v: &Value) -> u64 {
    v.as_u64().unwrap_or(0)
}

/// Map an HTTP error status to an adapter error. The body is only inspected for quota wording and
/// is never copied into the error (it may echo the prompt).
pub fn map_status(status: u16, body: &str) -> AdapterError {
    let lower = body.to_lowercase();
    match status {
        401 | 403 => AdapterError::new(ErrKind::Auth, "the provider rejected the key: check that it is complete, active and meant for this service"),
        429 if lower.contains("insufficient_quota")
            || lower.contains("billing")
            || lower.contains("credit")
            || lower.contains("quota") =>
        {
            AdapterError::new(
                ErrKind::QuotaExhausted,
                "provider quota or credit exhausted",
            )
        }
        429 => AdapterError::new(ErrKind::RateLimited, "the provider is rate limiting requests: try again in a minute"),
        408 | 500 | 502 | 503 | 504 | 529 => {
            AdapterError::new(ErrKind::Server, "the provider has a server problem: try again later")
        }
        404 => AdapterError::new(
            ErrKind::BadRequest,
            "the model or address was not found: check the model name in the providers file",
        ),
        413 => AdapterError::new(ErrKind::BadRequest, "the request was too large for the model"),
        400 | 422 => AdapterError::new(
            ErrKind::BadRequest,
            "the provider refused the request: the model name or a setting is not accepted",
        ),
        // Payment required: the account has no credit left for this model.
        402 => AdapterError::new(
            ErrKind::QuotaExhausted,
            "the provider asks for payment or credit (402): check the account and the model's free allowance",
        ),
        // Gone: NVIDIA retires models; the one in the providers file is no longer served.
        410 => AdapterError::new(
            ErrKind::BadRequest,
            "this model is no longer offered (410): choose another model in the providers file",
        ),
        // Only the number is shown, never the body (it may echo the prompt).
        other => AdapterError::new(
            ErrKind::BadRequest,
            &format!("the provider answered with an unexpected status ({other})"),
        ),
    }
}

pub fn parse_response(api: Api, body: &str) -> Result<Chunk, AdapterError> {
    let v: Value = serde_json::from_str(body).map_err(|_| parse_err("response is not JSON"))?;
    match api {
        Api::OpenAi => {
            let choice = v["choices"].get(0).ok_or_else(|| parse_err("no choices"))?;
            let text = choice["message"]["content"]
                .as_str()
                .ok_or_else(|| parse_err("no content"))?
                .to_string();
            Ok(Chunk {
                text,
                usage: v.get("usage").filter(|x| x.is_object()).map(|x| Usage {
                    input_tokens: u(&x["prompt_tokens"]),
                    output_tokens: u(&x["completion_tokens"]),
                }),
                finish: choice["finish_reason"].as_str().map(str::to_string),
            })
        }
        Api::Anthropic => {
            let parts = v["content"]
                .as_array()
                .ok_or_else(|| parse_err("no content"))?;
            let text: String = parts
                .iter()
                .filter(|p| p["type"] == "text")
                .filter_map(|p| p["text"].as_str())
                .collect();
            Ok(Chunk {
                text,
                usage: v.get("usage").filter(|x| x.is_object()).map(|x| Usage {
                    input_tokens: u(&x["input_tokens"]),
                    output_tokens: u(&x["output_tokens"]),
                }),
                finish: v["stop_reason"].as_str().map(str::to_string),
            })
        }
        Api::Gemini => {
            let cand = v["candidates"]
                .get(0)
                .ok_or_else(|| parse_err("no candidates"))?;
            let text: String = cand["content"]["parts"]
                .as_array()
                .ok_or_else(|| parse_err("no parts"))?
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect();
            Ok(Chunk {
                text,
                usage: v
                    .get("usageMetadata")
                    .filter(|x| x.is_object())
                    .map(|x| Usage {
                        input_tokens: u(&x["promptTokenCount"]),
                        output_tokens: u(&x["candidatesTokenCount"]),
                    }),
                finish: cand["finishReason"].as_str().map(str::to_string),
            })
        }
    }
}

/// Streaming responses as the chunks a reader would receive; a stream that ends without its
/// terminator yields a final error (the connection dropped mid-answer).
pub fn parse_stream(api: Api, body: &str) -> Vec<Result<Chunk, AdapterError>> {
    let events = sse::parse(body);
    let mut out: Vec<Result<Chunk, AdapterError>> = Vec::new();
    let early = || Err(AdapterError::new(ErrKind::Connect, "stream ended early"));
    match api {
        Api::OpenAi => {
            let mut done = false;
            for e in &events {
                if e.data.trim() == "[DONE]" {
                    done = true;
                    break;
                }
                let Ok(v) = serde_json::from_str::<Value>(&e.data) else {
                    out.push(Err(parse_err("bad stream event")));
                    return out;
                };
                if v.get("error").is_some() {
                    out.push(Err(AdapterError::new(
                        ErrKind::Server,
                        "provider error in stream",
                    )));
                    return out;
                }
                let choice = v["choices"].get(0);
                let text = choice
                    .and_then(|c| c["delta"]["content"].as_str())
                    .unwrap_or("")
                    .to_string();
                let finish = choice
                    .and_then(|c| c["finish_reason"].as_str())
                    .map(str::to_string);
                let usage = v.get("usage").filter(|x| x.is_object()).map(|x| Usage {
                    input_tokens: u(&x["prompt_tokens"]),
                    output_tokens: u(&x["completion_tokens"]),
                });
                if !text.is_empty() || finish.is_some() || usage.is_some() {
                    out.push(Ok(Chunk {
                        text,
                        usage,
                        finish,
                    }));
                }
            }
            if !done {
                out.push(early());
            }
        }
        Api::Anthropic => {
            let (mut input, mut done) = (0u64, false);
            let mut pending: Option<Chunk> = None;
            for e in &events {
                let Ok(v) = serde_json::from_str::<Value>(&e.data) else {
                    out.push(Err(parse_err("bad stream event")));
                    return out;
                };
                match v["type"].as_str().or(e.name.as_deref()).unwrap_or("") {
                    "message_start" => input = u(&v["message"]["usage"]["input_tokens"]),
                    "content_block_delta" => {
                        if let Some(t) = v["delta"]["text"].as_str() {
                            out.push(Ok(Chunk {
                                text: t.into(),
                                usage: None,
                                finish: None,
                            }));
                        }
                    }
                    "message_delta" => {
                        pending = Some(Chunk {
                            text: String::new(),
                            usage: Some(Usage {
                                input_tokens: input,
                                output_tokens: u(&v["usage"]["output_tokens"]),
                            }),
                            finish: v["delta"]["stop_reason"].as_str().map(str::to_string),
                        });
                    }
                    "message_stop" => done = true,
                    "error" => {
                        out.push(Err(AdapterError::new(
                            ErrKind::Server,
                            "provider error in stream",
                        )));
                        return out;
                    }
                    _ => {}
                }
            }
            if let Some(c) = pending {
                out.push(Ok(c));
            }
            if !done {
                out.push(early());
            }
        }
        Api::Gemini => {
            let mut finished = false;
            for e in &events {
                let Ok(v) = serde_json::from_str::<Value>(&e.data) else {
                    out.push(Err(parse_err("bad stream event")));
                    return out;
                };
                if v.get("error").is_some() {
                    out.push(Err(AdapterError::new(
                        ErrKind::Server,
                        "provider error in stream",
                    )));
                    return out;
                }
                let cand = &v["candidates"][0];
                let text: String = cand["content"]["parts"]
                    .as_array()
                    .map(|ps| ps.iter().filter_map(|p| p["text"].as_str()).collect())
                    .unwrap_or_default();
                let finish = cand["finishReason"].as_str().map(str::to_string);
                finished |= finish.is_some();
                let usage = v
                    .get("usageMetadata")
                    .filter(|x| x.is_object())
                    .map(|x| Usage {
                        input_tokens: u(&x["promptTokenCount"]),
                        output_tokens: u(&x["candidatesTokenCount"]),
                    });
                out.push(Ok(Chunk {
                    text,
                    usage,
                    finish,
                }));
            }
            if !finished {
                out.push(early());
            }
        }
    }
    out
}

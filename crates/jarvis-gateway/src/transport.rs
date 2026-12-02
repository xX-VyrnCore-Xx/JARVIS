//! HTTP transport abstraction. Production wiring of a real network client is deliberately absent
//! (it needs the owner's authorization for any provider use, decision D2); tests use recorded
//! fixtures through [`FixtureTransport`].

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    pub timeout_ms: u64,
}

#[derive(Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    Timeout,
    Connect,
}

pub trait Transport: Send + Sync {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError>;
}

/// The only transport wired into production until the owner authorizes provider use.
pub struct DisabledTransport;

impl Transport for DisabledTransport {
    fn send(&self, _: &HttpRequest) -> Result<HttpResponse, TransportError> {
        Err(TransportError::Connect)
    }
}

#[derive(Clone, Debug)]
pub enum Step {
    Respond { status: u16, body: String },
    Fail(TransportError),
}

/// Replays scripted responses per URL substring and records every request. A request with nothing
/// scripted fails loudly, so a test can never silently reach a provider.
#[derive(Default)]
pub struct FixtureTransport {
    script: Mutex<HashMap<String, VecDeque<Step>>>,
    sticky: Mutex<HashMap<String, Step>>,
    seen: Mutex<Vec<HttpRequest>>,
}

impl FixtureTransport {
    /// Queue a one-shot response for URLs containing `key`.
    pub fn push(&self, key: &str, step: Step) {
        self.script
            .lock()
            .unwrap()
            .entry(key.into())
            .or_default()
            .push_back(step);
    }

    /// Answer every request for `key` with `step` once the queue is empty (e.g. a persistent outage).
    pub fn always(&self, key: &str, step: Step) {
        self.sticky.lock().unwrap().insert(key.into(), step);
    }

    pub fn calls(&self, key: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.url.contains(key))
            .count()
    }

    pub fn requests(&self, key: &str) -> Vec<HttpRequest> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.url.contains(key))
            .cloned()
            .collect()
    }

    pub fn total_calls(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

impl Transport for FixtureTransport {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, TransportError> {
        self.seen.lock().unwrap().push(req.clone());
        let step = {
            let mut script = self.script.lock().unwrap();
            let mut hit = None;
            for (k, q) in script.iter_mut() {
                if req.url.contains(k.as_str()) {
                    if let Some(s) = q.pop_front() {
                        hit = Some(s);
                        break;
                    }
                }
            }
            hit.or_else(|| {
                self.sticky
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(k, _)| req.url.contains(k.as_str()))
                    .map(|(_, s)| s.clone())
            })
        };
        match step {
            Some(Step::Respond { status, body }) => Ok(HttpResponse { status, body }),
            Some(Step::Fail(e)) => Err(e),
            None => Err(TransportError::Connect), // nothing scripted: never reach a real provider
        }
    }
}

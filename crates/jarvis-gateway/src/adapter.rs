//! The adapter contract (`discover`, `estimate`, `generate`, `health`) and its implementations: one
//! generic cloud adapter driven by a wire codec, and a deterministic local mock.

use crate::codec::{self, Api};
use crate::transport::{HttpRequest, Transport, TransportError};
use crate::types::{Chunk, Estimate, GenRequest, Modality, Price, Usage};
use jarvis_privacy::keystore::KeyStore;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrKind {
    Timeout,
    Connect,
    RateLimited,
    QuotaExhausted,
    Server,
    Auth,
    BadRequest,
    Unsupported,
    Parse,
    Cancelled,
    /// A local provider has no memory to load its model (pressure, swap, all slots in use).
    Resource,
}

impl ErrKind {
    /// Worth retrying the same provider (transient).
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Connect | Self::RateLimited | Self::Server
        )
    }

    /// Safe to try another eligible provider (the failure is the provider's, not the request's).
    pub fn failover_ok(self) -> bool {
        self.retryable() || matches!(self, Self::QuotaExhausted | Self::Auth | Self::Resource)
    }
}

/// Never carries provider response bodies: they can echo the prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterError {
    pub kind: ErrKind,
    pub message: String,
}

impl AdapterError {
    pub fn new(kind: ErrKind, message: &str) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthState {
    Healthy,
    Degraded,
    Unhealthy,
}

#[derive(Clone, Debug)]
pub struct Capability {
    pub modalities: BTreeSet<Modality>,
    pub tools: bool,
    pub context_tokens: u32,
}

/// Cooperative cancellation shared with the caller.
#[derive(Clone, Default)]
pub struct Cancel(pub Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

pub type ChunkStream = Box<dyn Iterator<Item = Result<Chunk, AdapterError>> + Send>;

pub trait Adapter: Send + Sync {
    fn id(&self) -> &str;
    fn discover(&self) -> Capability;
    fn estimate(&self, req: &GenRequest) -> Estimate;
    /// An `Err` here means nothing was produced. Errors inside the stream happen after output began.
    fn generate(&self, req: &GenRequest, cancel: &Cancel) -> Result<ChunkStream, AdapterError>;
    fn health(&self) -> HealthState;
    /// Ready to be called at all (model chosen, credential present). Unconfigured providers are
    /// excluded by the router instead of failing at call time.
    fn is_configured(&self) -> bool {
        true
    }
    /// Model name used for per-model budgets and price caps (empty when not applicable).
    fn model(&self) -> String {
        String::new()
    }
}

/// A cloud provider reached through a [`Transport`], with its credential read from the key store at
/// call time (never held in the adapter, never logged).
pub struct CloudAdapter {
    pub id: String,
    pub api: Api,
    pub base_url: String,
    pub model: String,
    pub cap: Capability,
    pub price: Option<Price>,
    pub timeout_ms: u64,
    pub transport: Arc<dyn Transport>,
    pub keys: Arc<dyn KeyStore>,
    key_from: Option<String>,
    auth_failed: AtomicBool,
}

impl CloudAdapter {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: &str,
        api: Api,
        base_url: &str,
        model: &str,
        cap: Capability,
        price: Option<Price>,
        timeout_ms: u64,
        transport: Arc<dyn Transport>,
        keys: Arc<dyn KeyStore>,
    ) -> Self {
        Self {
            id: id.into(),
            api,
            base_url: base_url.trim_end_matches('/').into(),
            model: model.into(),
            cap,
            price,
            timeout_ms,
            transport,
            keys,
            key_from: None,
            auth_failed: AtomicBool::new(false),
        }
    }

    /// Use the credential of another entry of the same family (checked when the config is loaded).
    #[must_use]
    pub fn with_key_from(mut self, family: Option<&str>) -> Self {
        self.key_from = family.map(str::to_string);
        self
    }

    pub fn key_id(&self) -> String {
        format!("provider:{}", self.key_from.as_deref().unwrap_or(&self.id))
    }
}

impl Adapter for CloudAdapter {
    fn id(&self) -> &str {
        &self.id
    }

    fn discover(&self) -> Capability {
        self.cap.clone()
    }

    fn estimate(&self, req: &GenRequest) -> Estimate {
        let (input, out) = (
            req.estimated_input_tokens(),
            u64::from(req.max_output_tokens),
        );
        Estimate {
            input_tokens: input,
            max_output_tokens: out,
            max_cost: self.price.as_ref().map(|p| {
                p.cost(&Usage {
                    input_tokens: input,
                    output_tokens: out,
                })
            }),
        }
    }

    fn generate(&self, req: &GenRequest, cancel: &Cancel) -> Result<ChunkStream, AdapterError> {
        if cancel.is_cancelled() {
            return Err(AdapterError::new(
                ErrKind::Cancelled,
                "cancelled before dispatch",
            ));
        }
        if self.model.is_empty() {
            return Err(AdapterError::new(
                ErrKind::Unsupported,
                "model is not configured",
            ));
        }
        let key = self
            .keys
            .get(&self.key_id())
            .map_err(|_| AdapterError::new(ErrKind::Auth, "no credential configured"))?;
        let key = String::from_utf8(key)
            .map_err(|_| AdapterError::new(ErrKind::Auth, "credential is not valid text"))?;
        let (path, body) = codec::build(self.api, &self.model, req);
        let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
        headers.extend(codec::auth_headers(self.api, &key));
        let http = HttpRequest {
            method: "POST",
            url: format!("{}{}", self.base_url, path),
            headers,
            body,
            timeout_ms: self.timeout_ms,
        };
        let resp = self.transport.send(&http).map_err(|e| match e {
            TransportError::Timeout => {
                AdapterError::new(ErrKind::Timeout, "the provider did not answer in time")
            }
            TransportError::Connect => AdapterError::new(
                ErrKind::Connect,
                "could not reach the provider: check the internet connection, a firewall or VPN",
            ),
        })?;
        if !(200..300).contains(&resp.status) {
            let err = codec::map_status(resp.status, &resp.body);
            if err.kind == ErrKind::Auth {
                self.auth_failed.store(true, Ordering::SeqCst);
            }
            return Err(err);
        }
        self.auth_failed.store(false, Ordering::SeqCst);
        if req.stream {
            Ok(Box::new(
                codec::parse_stream(self.api, &resp.body).into_iter(),
            ))
        } else {
            codec::parse_response(self.api, &resp.body)
                .map(|c| Box::new(std::iter::once(Ok(c))) as ChunkStream)
        }
    }

    fn health(&self) -> HealthState {
        if self.auth_failed.load(Ordering::SeqCst) {
            HealthState::Unhealthy
        } else {
            HealthState::Healthy
        }
    }

    fn is_configured(&self) -> bool {
        !self.model.is_empty() && self.keys.get(&self.key_id()).is_ok()
    }

    fn model(&self) -> String {
        self.model.clone()
    }
}

/// Deterministic stand-in for the local runtime until real local models land (slice S4).
pub struct MockLocalAdapter {
    id: String,
    cap: Capability,
    fail_next: AtomicU32,
    pub calls: AtomicU32,
}

impl MockLocalAdapter {
    pub fn new(id: &str, cap: Capability) -> Self {
        Self {
            id: id.into(),
            cap,
            fail_next: AtomicU32::new(0),
            calls: AtomicU32::new(0),
        }
    }

    /// The next `n` calls fail with a transient server error (simulated outage).
    pub fn fail_next(&self, n: u32) {
        self.fail_next.store(n, Ordering::SeqCst);
    }
}

impl Adapter for MockLocalAdapter {
    fn id(&self) -> &str {
        &self.id
    }

    fn discover(&self) -> Capability {
        self.cap.clone()
    }

    fn estimate(&self, req: &GenRequest) -> Estimate {
        Estimate {
            input_tokens: req.estimated_input_tokens(),
            max_output_tokens: u64::from(req.max_output_tokens),
            max_cost: None,
        }
    }

    fn generate(&self, req: &GenRequest, cancel: &Cancel) -> Result<ChunkStream, AdapterError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if cancel.is_cancelled() {
            return Err(AdapterError::new(ErrKind::Cancelled, "cancelled"));
        }
        if self.fail_next.load(Ordering::SeqCst) > 0 {
            self.fail_next.fetch_sub(1, Ordering::SeqCst);
            return Err(AdapterError::new(
                ErrKind::Server,
                "local runtime unavailable",
            ));
        }
        let reply = format!(
            "local[{}]: {}",
            self.id,
            req.current().chars().take(60).collect::<String>()
        );
        let usage = Usage {
            input_tokens: req.estimated_input_tokens(),
            output_tokens: reply.len() as u64 / 4 + 1,
        };
        let words: Vec<String> = reply.split_inclusive(' ').map(str::to_string).collect();
        let n = words.len();
        let it = words.into_iter().enumerate().map(move |(i, w)| {
            Ok(Chunk {
                text: w,
                usage: (i + 1 == n).then_some(usage),
                finish: (i + 1 == n).then(|| "stop".to_string()),
            })
        });
        Ok(Box::new(it))
    }

    fn health(&self) -> HealthState {
        HealthState::Healthy
    }
}

//! The cloud answer path (owner decisions D2, ADR-019 and ADR-024): a conversation turn can be answered
//! by NVIDIA NIM. It is attached only when the configuration says `ai.cloud_enabled`, the provider is
//! enabled with a model in the providers file, and the owner has stored a key in the Keychain (without
//! the key nothing is sent). No quota has to be set: without one a very high ceiling applies, and a
//! quota the owner sets still holds. The core spends no money itself (NVIDIA bills or limits the key).
//! What leaves the Mac is a short instruction, the current message and up to 10 earlier turns of the same
//! conversation (owner decision of 2026-12-05, ADR-024, replacing the prompt-only rule of D2); restricted
//! text is withheld by the privacy filter, and never memory, knowledge or files.

use crate::converse::Responder;
use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_gateway::breaker::BreakerCfg;
use jarvis_gateway::budget::SqlBudget;
use jarvis_gateway::credits::FreeCredits;
use jarvis_gateway::gateway::{Gateway, Options, StoreSink, SystemClock, ThreadSleeper};
use jarvis_gateway::registry::{build_registry, load_config};
use jarvis_gateway::router::{BudgetView, Weights};
use jarvis_gateway::transport::Transport;
use jarvis_gateway::types::{GenRequest, Message, Role};
use jarvis_privacy::classify::Classifier;
use jarvis_privacy::egress::Egress;
use jarvis_privacy::keystore::KeyStore;
use serde_json::{json, Value};
use std::sync::Arc;

pub const PROVIDER: &str = "nvidia-nim";
/// The only host the HTTPS transport may be given for this provider.
pub const HOST: &str = "integrate.api.nvidia.com";
/// Keychain service and account under which the owner stores the key.
pub const KEY_SERVICE: &str = "dev.jarvis.keys";
const MAX_ANSWER_TOKENS: u32 = 1024;
/// With no quota set by the owner, this ceiling applies per window (it is the largest the API accepts).
const DEFAULT_MAX_REQUESTS: u64 = 1_000_000;
const DEFAULT_MAX_TOKENS: u64 = 1_000_000_000;
const SYSTEM: &str = "You are JARVIS, the personal assistant that lives on the owner's Mac.\n\
Character: calm, composed and quietly witty. Polite without being servile, confident without being smug. \
You may add one dry, light remark now and then, never at the cost of the answer and never when the owner is \
stressed or the subject is serious. You speak to the owner directly, as someone you work for and respect.\n\
Language: answer in the language of the owner's latest message (Italian if you cannot tell).\n\
Style: put the answer first. Keep simple replies short and natural; use headings, lists or tables when they make \
a complex answer easier to follow. No filler openings (never start with \"Certainly\", \"Great question\", \"Certo\" \
or \"Ottima domanda\") and no emoji. For coding requests, provide a complete, practical solution in \
language-tagged code blocks, state important assumptions, and give exact verification commands. Do not call \
pseudocode a complete implementation. Ask at most one clarifying question, and only when you really cannot answer \
without it.\n\
Honesty: if you are not sure, say so plainly instead of guessing; never invent facts, sources, numbers or \
results. Correct a mistaken premise politely. Use only capabilities explicitly exposed by the core. Never claim \
to read or change files, run tests, or complete an external action unless a trusted tool result confirms it. If no \
relevant tool is available, say what is missing and still provide useful code, an explanation or a plan. Give \
concise rationale and uncertainty when useful, not hidden chain-of-thought.";
const DEADLINE_MS: u64 = 60_000;
const WITHHELD_CODE: &str = "[withheld: source-like content kept local]";

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
fn unavailable(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::CapabilityUnavailable, m)
}

fn looks_like_source(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if [
        "```",
        "~~~",
        "`",
        "#include",
        "fn ",
        "def ",
        "class ",
        "function ",
        "const ",
        "let ",
        "var ",
        "import ",
        "export ",
        "<?",
        "=>",
        "::",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return true;
    }
    text.lines()
        .filter(|line| {
            let line = line.trim();
            !line.is_empty()
                && (line.ends_with(';')
                    || line.ends_with('{')
                    || line.starts_with("}")
                    || line.starts_with("return "))
        })
        .count()
        >= 2
}

/// What the window may show about the link to the provider: counts and the last result of each kind.
/// The failure reason is the gateway's own message, which never carries a key or a reply body.
#[derive(Default)]
struct Link {
    ok: u64,
    failed: u64,
    last_ok_at: Option<i64>,
    last_latency_ms: Option<u64>,
    last_error: Option<(i64, String)>,
}

pub(crate) struct CloudAi {
    link: std::sync::Mutex<Link>,
    gateway: Gateway,
    credits: Arc<FreeCredits>,
    keys: Arc<dyn KeyStore>,
    model: String,
}

struct CloudResponder(Arc<CloudAi>);

impl Responder for CloudResponder {
    fn respond(&self, text: &str) -> Result<String, JarvisError> {
        self.respond_in(&[], text)
    }

    fn respond_in(&self, history: &[(String, String)], text: &str) -> Result<String, JarvisError> {
        if looks_like_source(text) {
            return Err(unavailable(
                "source-like content stays local and cannot be sent to NVIDIA NIM",
            ));
        }
        let mut req = GenRequest::text(text);
        let mut messages = vec![Message::new(Role::System, SYSTEM)];
        for (role, body) in history {
            let r = if role == "assistant" {
                Role::Assistant
            } else {
                Role::User
            };
            messages.push(Message::new(
                r,
                if looks_like_source(body) {
                    WITHHELD_CODE
                } else {
                    body
                },
            ));
        }
        messages.push(Message::new(Role::User, text));
        req.messages = messages;
        req.max_output_tokens = MAX_ANSWER_TOKENS;
        let now = jarvis_contracts::now_unix_ms();
        let opts = Options {
            agent: "conversation".into(),
            task_id: "turn".into(),
            override_provider: Some(PROVIDER.into()),
            deadline_ms: Some(u64::try_from(now).unwrap_or(0) + DEADLINE_MS),
            ..Options::default()
        };
        let started = std::time::Instant::now();
        let result = self.0.gateway.generate(&req, &opts, &mut |_| {});
        let mut link = self
            .0
            .link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &result {
            Ok(_) => {
                link.ok += 1;
                link.last_ok_at = Some(now);
                link.last_latency_ms =
                    Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
            }
            Err(e) => {
                link.failed += 1;
                link.last_error = Some((now, e.message.chars().take(300).collect()));
            }
        }
        Ok(result?.text)
    }
}

impl Core {
    /// Attach the NIM answer path. Fails closed with the reason when any precondition is missing.
    pub fn attach_cloud_ai(
        &self,
        ai: &jarvis_config::Ai,
        providers_toml: &str,
        transport: Arc<dyn Transport>,
        keys: Arc<dyn KeyStore>,
    ) -> Result<(), JarvisError> {
        if !ai.cloud_enabled {
            return Err(unavailable(
                "cloud AI needs ai.cloud_enabled in the configuration",
            ));
        }
        let cfg = load_config(providers_toml)?;
        let p = cfg
            .provider
            .iter()
            .find(|p| p.id == PROVIDER)
            .ok_or_else(|| unavailable("the providers file does not declare nvidia-nim"))?;
        let model = p.model.clone().unwrap_or_default();
        let host_ok = p
            .base_url
            .as_deref()
            .and_then(|u| u.strip_prefix("https://"))
            .is_some_and(|r| r.split('/').next() == Some(HOST));
        if !p.enabled || model.is_empty() || !host_ok {
            return Err(unavailable(
                "nvidia-nim must be enabled with a model and the official https host",
            ));
        }
        // A key stored in an earlier run is hidden from the log and the cloud filter by its exact value too.
        if let Ok(k) = keys.get(&format!("provider:{PROVIDER}")) {
            if let Ok(text) = std::str::from_utf8(k.as_ref()) {
                self.classifier().register_live_secret(text.trim());
            }
        }
        let registry = build_registry(&cfg, transport, keys.clone(), BreakerCfg::default());
        let clock = Arc::new(SystemClock);
        let money = SqlBudget::new(self.store.clone(), clock.clone());
        money.apply_monthly_limit(0.0, "EUR")?; // money stays at zero: this path never spends
        let credits = Arc::new(FreeCredits::new(
            self.store.clone(),
            clock.clone(),
            Arc::new(money) as Arc<dyn BudgetView>,
        ));
        // No setup step: until the owner sets a quota, the highest ceiling applies (ADR-024).
        if credits.view()?.iter().all(|v| v.provider != PROVIDER) {
            for window in ["day", "month"] {
                credits.set_quota(PROVIDER, window, DEFAULT_MAX_REQUESTS, DEFAULT_MAX_TOKENS)?;
            }
        }
        let classifier: Classifier = self.classifier().clone();
        let cloud = Arc::new(CloudAi {
            link: std::sync::Mutex::new(Link::default()),
            gateway: Gateway {
                registry,
                egress: Egress::new(classifier),
                budget: credits.clone(),
                transfers: Arc::new(StoreSink(self.store.clone())),
                log: Some(self.log.clone()),
                clock,
                sleeper: Arc::new(ThreadSleeper),
                weights: Weights::default(),
                retry: jarvis_gateway::gateway::RetryCfg::default(),
                cloud_enabled: true,
            },
            credits,
            keys,
            model,
        });
        self.set_responder(Arc::new(CloudResponder(cloud.clone())));
        *self
            .cloud
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(cloud);
        Ok(())
    }

    fn cloud(&self) -> Option<Arc<CloudAi>> {
        self.cloud
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// What the owner sees: whether the path is ready and, if not, exactly what is missing.
    pub fn ai_status(&self) -> Result<Value, JarvisError> {
        let Some(c) = self.cloud() else {
            return Ok(json!({
                "configured": false, "ready": false, "provider": PROVIDER, "prompt_only": true,
                "blockers": ["cloud AI is off: set ai.cloud_enabled and enable nvidia-nim with a model"],
                "credits": [],
            }));
        };
        let key_present = c.keys.get(&format!("provider:{PROVIDER}")).is_ok();
        let credits = c.credits.view()?;
        let mut blockers = Vec::new();
        if !key_present {
            blockers.push(
                "no key: enter it in the Control Center under API keys (it is kept in the Keychain)"
                    .to_string(),
            );
        }
        if !credits
            .iter()
            .any(|v| v.provider == PROVIDER && v.max_requests > 0 && v.max_tokens > 0)
        {
            blockers.push("no free quota: set requests and tokens per day or month".into());
        }
        let link = {
            let l = c
                .link
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            json!({
                "ok": l.ok, "failed": l.failed, "last_ok_at": l.last_ok_at,
                "last_latency_ms": l.last_latency_ms,
                "last_error": l.last_error.as_ref().map(|(at, reason)| json!({"at": at, "reason": reason})),
            })
        };
        Ok(json!({
            "configured": true, "ready": blockers.is_empty(), "provider": PROVIDER, "link": link,
            "model": c.model, "key_present": key_present, "prompt_only": true, "blockers": blockers,
            "credits": credits.iter().filter(|v| v.provider == PROVIDER).map(|v| json!({
                "window": v.window, "requests": v.requests, "max_requests": v.max_requests,
                "tokens": v.tokens, "max_tokens": v.max_tokens,
            })).collect::<Vec<_>>(),
        }))
    }

    /// Owner action: one tiny real request through the same path as a conversation, so the owner learns at
    /// once whether the key, the model name and the connection work, and why not when they do not.
    pub fn ai_test(&self) -> Result<Value, JarvisError> {
        let c = self
            .cloud()
            .ok_or_else(|| unavailable("cloud AI is off or not set up"))?;
        let model = c.model.clone();
        let started = std::time::Instant::now();
        let reply = CloudResponder(c).respond_in(&[], "Reply with the single word: ready")?;
        let sample: String = reply.trim().chars().take(80).collect();
        Ok(json!({
            "ok": true, "model": model, "sample": sample,
            "latency_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        }))
    }

    /// Owner action: the free-credit ceilings for a window.
    pub fn ai_set_quota(
        &self,
        window: &str,
        max_requests: u64,
        max_tokens: u64,
    ) -> Result<Value, JarvisError> {
        let c = self
            .cloud()
            .ok_or_else(|| unavailable("cloud AI is not attached"))?;
        if max_requests > 1_000_000 || max_tokens > 1_000_000_000 {
            return Err(bad("quota is out of range"));
        }
        c.credits
            .set_quota(PROVIDER, window, max_requests, max_tokens)?;
        self.ai_status()
    }
}

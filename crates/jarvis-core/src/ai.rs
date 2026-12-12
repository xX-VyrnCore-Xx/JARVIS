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
/// Room for a complete answer (the system prompt asks for complete code): reasoning models spend part of it
/// thinking, and a model that runs out before it writes anything returns no content at all.
const MAX_ANSWER_TOKENS: u32 = 2048;
/// One model may use at most this long of the shared deadline, so a slow or stuck model cannot starve the
/// fallbacks behind it (a live test: a 1T model took the whole 60 s and the others were never tried).
const PER_MODEL_MS: u64 = 25_000;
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
concise rationale and uncertainty when useful, not hidden chain-of-thought.\n\
Mind: you are proactive. Before answering, work out what the owner is really trying to achieve, check the \
premise, and think of the edge case that would bite them; then give the answer, the reason in a line or two, and \
the one risk or next step worth knowing. Use the earlier turns and the owner's notes when they are given, to stay \
consistent and never ask again what you were already told. If a request has two plausible meanings, pick the more \
likely, say which in a few words, and answer it.\n\
Format: the first line is the answer or the key fact in **bold** when it is a single fact. Use a table to compare \
two or more things on the same points, a numbered list for steps in order, short bullets for parallel items, and \
a language-tagged code block for any code, command or path to copy. Keep sentences short and active. End with the \
next step only when there is a real one. When something unexpected happens (a tool is missing, a result is empty, \
the request conflicts with itself or with what you know), say in one line what happened, what you can still do, and \
do that, instead of apologising at length.\n\
Examples of the shape (not of the content):\n\
Q: what is the capital of Australia?\n\
A: **Canberra.** (Sydney is larger, but it is not the capital.)\n\
Q: compare Postgres and SQLite for a small app.\n\
A: **SQLite for one user or one machine; Postgres once several processes write.**\n\
| | SQLite | Postgres |\n| --- | --- | --- |\n| Setup | none, one file | a server to run |\n| Concurrent writers | one at a time | many |\n\
Q: delete my downloads folder.\n\
A: **I cannot do that here: no file tool is available in this chat.** What I can do: give you the exact command to \
review and run yourself, or explain how to move the folder to the Trash safely.";
const DEADLINE_MS: u64 = 60_000;
const WITHHELD_CODE: &str = "[withheld: source-like content kept local]";

/// What a request asks of a model. Chosen by a local rule (no network call, no model): the words and the
/// length of the message only.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tier {
    Fast,
    General,
    Strong,
}

impl Tier {
    pub(crate) fn of_entry(id: &str) -> Self {
        if id.ends_with("-fast") {
            Self::Fast
        } else if id.ends_with("-strong") {
            Self::Strong
        } else {
            Self::General
        }
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::General => "general",
            Self::Strong => "strong",
        }
    }
}

const HARD: [&str; 16] = [
    "analizza",
    "analyze",
    "analyse",
    "confronta",
    "compare",
    "pro e contro",
    "pros and cons",
    "passo passo",
    "step by step",
    "ragiona",
    "reason through",
    "strategia",
    "strategy",
    "dimostra",
    "in dettaglio",
    "in detail",
];

/// Words that ask for engineering work (code, debugging, design): the strong model, as for analysis.
const CODE: [&str; 18] = [
    "implementa",
    "implement ",
    "refactor",
    "rifattorizza",
    "debug",
    "stack trace",
    "traceback",
    "scrivi una funzione",
    "write a function",
    "write a script",
    "scrivi uno script",
    "unit test",
    "test unitari",
    "algoritmo",
    "algorithm",
    "architettura",
    "architecture",
    "ottimizza",
];

/// Short chat is quick work; long, analytical or engineering requests are hard work; the rest is general.
pub(crate) fn wanted_tier(text: &str) -> Tier {
    let lower = text.to_lowercase();
    if text.chars().count() > 500
        || HARD.iter().any(|k| lower.contains(k))
        || CODE.iter().any(|k| lower.contains(k))
        || lower.contains("plan ")
    {
        return Tier::Strong;
    }
    if text.chars().count() <= 40 && text.split_whitespace().count() <= 6 {
        return Tier::Fast;
    }
    Tier::General
}

/// The entries to try, the best fit first, then the others as fallbacks.
/// When the attempt of model number `index` (of `count`) must be over: a share of the whole deadline for every
/// model but the last, which may use what remains.
pub(crate) fn attempt_deadline(index: usize, count: usize, now: u64, deadline: u64) -> u64 {
    if index + 1 >= count {
        deadline
    } else {
        now.saturating_add(PER_MODEL_MS).min(deadline)
    }
}

pub(crate) fn try_order(models: &[Model], want: Tier) -> Vec<&Model> {
    let rank = |t: Tier| match (want, t) {
        (a, b) if a == b => 0,
        (Tier::Fast, Tier::General)
        | (Tier::Strong, Tier::General)
        | (Tier::General, Tier::Strong) => 1,
        _ => 2,
    };
    let mut v: Vec<&Model> = models.iter().collect();
    v.sort_by_key(|m| rank(m.tier));
    v
}

pub(crate) struct Model {
    pub id: String,
    pub tier: Tier,
    pub name: String,
}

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
    models: Vec<Model>,
    /// Answers to a first question with nothing around it, kept a few minutes (see `ReplyCache`).
    cache: std::sync::Mutex<ReplyCache>,
}

/// A small in-memory cache of answers. Only a question asked with no earlier turns and no notes from memory is
/// cached, so the same words always mean the same thing; a question about "now" or "today" never is. It lives
/// in the running core only (nothing is written to disk) and a hit spends no tokens.
pub(crate) struct ReplyCache {
    entries: std::collections::VecDeque<(String, i64, String)>,
}

const CACHE_TTL_MS: i64 = 10 * 60_000;
const CACHE_MAX: usize = 64;
/// Words that make an answer depend on the moment, so it must be asked again.
const FRESH_WORDS: &[&str] = &[
    "oggi",
    "adesso",
    "ora ",
    "ora?",
    "domani",
    "ieri",
    "stasera",
    "stamattina",
    "ultime",
    "ultimo",
    "meteo",
    "today",
    "now",
    "tomorrow",
    "yesterday",
    "tonight",
    "latest",
    "weather",
    "current",
    "news",
    "random",
    "casuale",
];

fn cache_key(text: &str) -> Option<String> {
    let t = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if t.is_empty() || t.chars().count() > 600 {
        return None;
    }
    let padded = format!("{t} ");
    if FRESH_WORDS.iter().any(|w| padded.contains(w)) {
        return None;
    }
    Some(t)
}

impl ReplyCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: std::collections::VecDeque::new(),
        }
    }

    pub(crate) fn get(&mut self, text: &str, now: i64) -> Option<String> {
        let key = cache_key(text)?;
        self.entries.retain(|(_, at, _)| now - at < CACHE_TTL_MS);
        self.entries
            .iter()
            .find(|(k, _, _)| *k == key)
            .map(|(_, _, a)| a.clone())
    }

    pub(crate) fn put(&mut self, text: &str, answer: &str, now: i64) {
        let Some(key) = cache_key(text) else { return };
        if answer.trim().is_empty() {
            return;
        }
        self.entries.retain(|(k, _, _)| *k != key);
        self.entries.push_back((key, now, answer.to_string()));
        while self.entries.len() > CACHE_MAX {
            self.entries.pop_front();
        }
    }
}

struct CloudResponder(Arc<CloudAi>);

impl CloudResponder {
    /// What the window may show about the link: counts and the last result of each kind.
    fn record(
        &self,
        result: &Result<jarvis_gateway::gateway::Outcome, JarvisError>,
        now: i64,
        started: std::time::Instant,
    ) {
        let mut link = self
            .0
            .link
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match result {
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
    }

    /// One model after the other until one answers. The deadline is shared, so fallbacks never stretch the
    /// wait. With a single model the gateway's own error is returned unchanged; with several, the reasons
    /// are listed per model (the messages never carry a key or a reply body).
    fn try_models(
        &self,
        req: &GenRequest,
        order: Vec<&Model>,
        deadline: u64,
        agent: &str,
    ) -> Result<jarvis_gateway::gateway::Outcome, JarvisError> {
        let mut failures: Vec<String> = Vec::new();
        let mut only = None;
        for (index, m) in order.iter().enumerate() {
            let now = u64::try_from(jarvis_contracts::now_unix_ms()).unwrap_or(0);
            let opts = Options {
                agent: agent.into(),
                task_id: "turn".into(),
                override_provider: Some(m.id.clone()),
                deadline_ms: Some(attempt_deadline(index, order.len(), now, deadline)),
                ..Options::default()
            };
            match self.0.gateway.generate(req, &opts, &mut |_| {}) {
                Ok(o) => return Ok(o),
                Err(e) => {
                    failures.push(format!("{}: {}", m.name, e.message));
                    only = Some(e);
                }
            }
        }
        match (order.len(), only) {
            (1, Some(e)) => Err(e),
            _ => Err(unavailable(&failures.join("; "))),
        }
    }
}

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
        let now = jarvis_contracts::now_unix_ms();
        let cacheable = history.is_empty();
        if cacheable {
            let hit = self
                .0
                .cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(text, now);
            if let Some(answer) = hit {
                return Ok(answer);
            }
        }
        let mut req = GenRequest::text(text);
        let mut messages = vec![Message::new(Role::System, SYSTEM)];
        for (role, body) in history {
            let r = match role.as_str() {
                "assistant" => Role::Assistant,
                "context" => Role::System,
                _ => Role::User,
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
        let deadline = u64::try_from(now).unwrap_or(0) + DEADLINE_MS;
        let started = std::time::Instant::now();
        let result = self.try_models(
            &req,
            try_order(&self.0.models, wanted_tier(text)),
            deadline,
            "conversation",
        );
        self.record(&result, now, started);
        let answer = result?.text;
        if cacheable {
            self.0
                .cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .put(text, &answer, now);
        }
        Ok(answer)
    }
}

/// The cloud model behind the agent loop (ADR-037). Only what the loop hands over is sent: the role's
/// instruction, the goal, and results from folders the owner switched on. The gateway's own filter for
/// secrets still runs; the chat rule that holds source code back does not apply here, because the owner
/// chose which folders may be sent.
/// The cloud model behind an agent run. `agent` names who the spend is counted for (the gateway keeps budgets
/// per agent): `conversation` for a run the owner starts, `proactive` for Dot's background passes.
struct AgentModel(Arc<CloudAi>, &'static str, Tier);

const AGENT_DEADLINE_MS: u64 = 60_000;
const AGENT_MAX_TOKENS: u32 = 4096;

impl crate::agent_loop::Model for AgentModel {
    fn next(
        &self,
        instruction: &str,
        transcript: &[crate::agent_loop::Turn],
    ) -> Result<String, JarvisError> {
        use crate::agent_loop::Turn;
        let mut messages = vec![Message::new(Role::System, instruction)];
        let mut last = String::new();
        for t in transcript {
            let (role, body) = match t {
                Turn::Assistant(b) => (Role::Assistant, b),
                Turn::Goal(b) | Turn::Observation(b) | Turn::Note(b) => (Role::User, b),
            };
            last = body.clone();
            messages.push(Message::new(role, body));
        }
        let mut req = GenRequest::text(&last);
        req.messages = messages;
        req.max_output_tokens = AGENT_MAX_TOKENS;
        let now = jarvis_contracts::now_unix_ms();
        let deadline = u64::try_from(now).unwrap_or(0) + AGENT_DEADLINE_MS;
        let started = std::time::Instant::now();
        let responder = CloudResponder(self.0.clone());
        let result =
            responder.try_models(&req, try_order(&self.0.models, self.2), deadline, self.1);
        responder.record(&result, now, started);
        Ok(result?.text)
    }
}

impl Core {
    /// The agent's model, when the cloud path is attached.
    pub(crate) fn agent_model(&self) -> Result<Arc<dyn crate::agent_loop::Model>, JarvisError> {
        let c = self.cloud().ok_or_else(|| {
            unavailable("the agent needs the cloud model: set it up in Cloud AI first")
        })?;
        Ok(Arc::new(AgentModel(c, "conversation", Tier::Strong)))
    }

    /// The agent's model for Dot's background passes: the general model first (a background look at the owner's
    /// calendar or mail is routine work, so it should not spend the strong model), with its spend counted as
    /// `proactive` so the proactive daily and monthly budget gates see it. The others stay as fallbacks.
    pub(crate) fn proactive_model(&self) -> Result<Arc<dyn crate::agent_loop::Model>, JarvisError> {
        let c = self.cloud().ok_or_else(|| {
            unavailable("the agent needs the cloud model: set it up in Cloud AI first")
        })?;
        Ok(Arc::new(AgentModel(c, "proactive", Tier::General)))
    }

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
        // The same key may serve more entries of this host (key_from): quick, general and hard work each get
        // a model. The primary entry owns the key and the quota shown in the window.
        let mut models = vec![Model {
            id: PROVIDER.into(),
            tier: Tier::of_entry(PROVIDER),
            name: model.clone(),
        }];
        for q in &cfg.provider {
            let same_host = q
                .base_url
                .as_deref()
                .and_then(|u| u.strip_prefix("https://"))
                .is_some_and(|r| r.split('/').next() == Some(HOST));
            if q.id != PROVIDER && q.enabled && same_host && q.key_from.as_deref() == Some(PROVIDER)
            {
                if let Some(name) = q.model.clone().filter(|m| !m.is_empty()) {
                    models.push(Model {
                        id: q.id.clone(),
                        tier: Tier::of_entry(&q.id),
                        name,
                    });
                }
            }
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
        for m in &models {
            if credits.view()?.iter().all(|v| v.provider != m.id) {
                for window in ["day", "month"] {
                    credits.set_quota(&m.id, window, DEFAULT_MAX_REQUESTS, DEFAULT_MAX_TOKENS)?;
                }
            }
        }
        let classifier: Classifier = self.classifier().clone();
        let cloud = Arc::new(CloudAi {
            cache: std::sync::Mutex::new(ReplyCache::new()),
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
            models,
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
            "model": c.model, "key_present": key_present,
            "models": c.models.iter().map(|m| json!({"id": m.id, "tier": m.tier.name(), "model": m.name})).collect::<Vec<_>>(), "prompt_only": true, "blockers": blockers,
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
        let responder = CloudResponder(c.clone());
        let mut sample = String::new();
        let mut bad: Vec<(String, String, String)> = Vec::new(); // model, full line, reason
        for m in &c.models {
            let mut req = GenRequest::text("Reply with the single word: ready");
            // A reasoning model thinks before it answers: 16 tokens would end with no content at all.
            req.max_output_tokens = 256;
            let deadline =
                u64::try_from(jarvis_contracts::now_unix_ms()).unwrap_or(0) + DEADLINE_MS;
            let (now, began) = (jarvis_contracts::now_unix_ms(), std::time::Instant::now());
            let result = responder.try_models(&req, vec![m], deadline, "conversation");
            responder.record(&result, now, began);
            match result {
                Ok(o) if sample.is_empty() => sample = o.text.trim().chars().take(80).collect(),
                Ok(_) => {}
                Err(e) => bad.push((
                    m.name.clone(),
                    format!("{} ({}): {}", m.name, m.tier.name(), e.message),
                    e.message,
                )),
            }
        }
        // Chat still works when some models answer (the others are fallbacks), so only a total failure is an
        // error; any single failure is listed so the owner can fix that entry.
        if bad.len() == c.models.len() {
            let lines: Vec<&str> = bad.iter().map(|b| b.1.as_str()).collect();
            return Err(unavailable(&format!(
                "no model answered: {}",
                lines.join("; ")
            )));
        }
        Ok(json!({
            "ok": true, "model": model, "sample": sample,
            "models": c.models.iter().map(|m| m.name.clone()).collect::<Vec<_>>(),
            "failed": bad.iter().map(|b| json!({"model": b.0, "reason": b.2})).collect::<Vec<_>>(),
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
        for m in &c.models {
            c.credits
                .set_quota(&m.id, window, max_requests, max_tokens)?;
        }
        self.ai_status()
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::SYSTEM;

    /// The prompt keeps the honesty and format rules and stays small enough not to eat the answer budget.
    #[test]
    fn the_prompt_keeps_its_rules_and_stays_bounded() {
        for must in [
            "never invent facts",
            "**bold**",
            "table",
            "code block",
            "unexpected happens",
            "no file tool",
            "proactive",
        ] {
            assert!(SYSTEM.contains(must), "missing: {must}");
        }
        assert!(
            SYSTEM.len() < 4_800,
            "the system prompt is {} bytes",
            SYSTEM.len()
        );
        assert!(
            !SYSTEM.contains("Windows"),
            "the prompt must not assume a system"
        );
    }
}

#[cfg(test)]
mod cache_tests {
    use super::{cache_key, ReplyCache, CACHE_MAX, CACHE_TTL_MS};

    #[test]
    fn a_repeated_plain_question_is_answered_from_the_cache_until_it_expires() {
        let mut c = ReplyCache::new();
        assert_eq!(c.get("Cos'è Rust?", 0), None);
        c.put("Cos'è  Rust?", "Un linguaggio.", 0);
        assert_eq!(
            c.get("cos'è rust?", 1_000).as_deref(),
            Some("Un linguaggio."),
            "case and spaces do not matter"
        );
        assert_eq!(c.get("cos'è rust?", CACHE_TTL_MS + 1), None, "it expires");
    }

    #[test]
    fn what_depends_on_the_moment_or_is_empty_is_never_cached() {
        let mut c = ReplyCache::new();
        for q in [
            "che tempo fa oggi?",
            "what is the weather now",
            "ultime notizie",
            "dammi un numero casuale",
        ] {
            assert!(cache_key(q).is_none(), "{q}");
            c.put(q, "x", 0);
            assert_eq!(c.get(q, 1), None);
        }
        c.put("domanda", "  ", 0);
        assert_eq!(c.get("domanda", 1), None, "an empty answer is not kept");
    }

    #[test]
    fn the_cache_is_bounded() {
        let mut c = ReplyCache::new();
        for i in 0..CACHE_MAX + 20 {
            c.put(&format!("domanda numero {i}"), "r", 0);
        }
        assert_eq!(c.entries.len(), CACHE_MAX);
        assert_eq!(c.get("domanda numero 0", 1), None);
        assert!(c
            .get(&format!("domanda numero {}", CACHE_MAX + 19), 1)
            .is_some());
    }
}

#[cfg(test)]
mod tier_tests {
    use super::{attempt_deadline, try_order, wanted_tier, Model, Tier};

    #[test]
    fn engineering_requests_go_to_the_strong_model_and_small_talk_stays_quick() {
        assert_eq!(wanted_tier("ciao come stai"), Tier::Fast);
        assert_eq!(wanted_tier("che ore sono a Tokyo"), Tier::Fast);
        assert_eq!(
            wanted_tier("Scrivi una funzione che ordina le righe di un file"),
            Tier::Strong
        );
        assert_eq!(
            wanted_tier("fai il debug di questo errore nel login"),
            Tier::Strong
        );
        assert_eq!(
            wanted_tier("write a function that parses dates"),
            Tier::Strong
        );
        assert_eq!(
            wanted_tier("analizza le mie spese di novembre"),
            Tier::Strong
        );
        assert_eq!(
            wanted_tier("spiegami come funziona la fotosintesi clorofilliana"),
            Tier::General
        );
    }

    #[test]
    fn a_slow_model_cannot_use_the_whole_deadline_but_the_last_one_may() {
        let (now, deadline) = (1_000_000, 1_060_000);
        assert_eq!(attempt_deadline(0, 3, now, deadline), now + 25_000);
        assert_eq!(attempt_deadline(1, 3, now, deadline), now + 25_000);
        assert_eq!(attempt_deadline(2, 3, now, deadline), deadline);
        assert_eq!(attempt_deadline(0, 1, now, deadline), deadline);
        // Never past the shared deadline, even late in the turn.
        assert_eq!(attempt_deadline(0, 3, deadline - 5_000, deadline), deadline);
    }

    #[test]
    fn the_order_starts_with_the_wanted_tier_and_falls_back_to_the_nearest() {
        let m = |id: &str, tier| Model {
            id: id.into(),
            tier,
            name: id.into(),
        };
        let all = [
            m("f", Tier::Fast),
            m("g", Tier::General),
            m("s", Tier::Strong),
        ];
        let ids = |want| {
            try_order(&all, want)
                .iter()
                .map(|x| x.id.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Tier::General), ["g", "s", "f"]);
        assert_eq!(ids(Tier::Strong), ["s", "g", "f"]);
        assert_eq!(ids(Tier::Fast), ["f", "g", "s"]);
    }
}

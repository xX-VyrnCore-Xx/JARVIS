//! Agent profiles and factory (M5 slice S4, REQ-AGENTS-001/002). An agent is a capability profile
//! plus a validated manifest, not a process. What an agent may call is the intersection of what it
//! asks for, its profile, the policy and its parent; limits on depth, children, live agents,
//! lifetime and calls are checked in one transaction so they hold under concurrency.

mod coordination;
mod profiles;

pub use coordination::{Coordinator, Evidence, Limits, Performance};

pub use profiles::{profiles, Profile};

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::policy::Risk;
use jarvis_store::Store;
use jarvis_tools::builtin_catalog;
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::Value;
use std::collections::BTreeSet;

pub const MAX_BUDGET_CALLS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Permanent,
    Temporary,
}

impl Kind {
    const fn db(self) -> &'static str {
        match self {
            Self::Permanent => "permanent",
            Self::Temporary => "temporary",
        }
    }
}

/// What the owner's policy lets any agent do at all.
#[derive(Debug, Clone)]
pub struct Policy {
    pub allowed_tools: BTreeSet<String>,
    pub max_depth: u32,
    pub max_children: u32,
    pub max_live: u32,
    pub max_ttl_ms: i64,
}

impl Policy {
    /// Every catalog tool whose risk class is at most `max`, with the default limits.
    pub fn up_to(max: Risk) -> Self {
        Self {
            allowed_tools: builtin_catalog()
                .into_iter()
                .filter(|m| m.risk <= max)
                .map(|m| m.id)
                .collect(),
            max_depth: 3,
            max_children: 4,
            max_live: 16,
            max_ttl_ms: 24 * 3_600_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: String,
    pub version: String,
    pub kind: Kind,
    pub profile: String,
    pub objective: String,
    pub tools: Vec<String>,
    pub context_scope: Vec<String>,
    pub budget_calls: u32,
    pub expires_at_ms: Option<i64>,
    pub parent: Option<String>,
}

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

fn exhausted(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::ResourceExhausted, m)
}

fn name_ok(s: &str, extra: &[u8]) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || extra.contains(&b))
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, JarvisError> {
        let v: Value = serde_json::from_str(text).map_err(|_| invalid("manifest is not JSON"))?;
        let o = v
            .as_object()
            .ok_or_else(|| invalid("manifest must be an object"))?;
        const KEYS: [&str; 11] = [
            "schema_version",
            "id",
            "version",
            "kind",
            "profile",
            "objective",
            "tools",
            "context_scope",
            "budget_calls",
            "expires_at_ms",
            "parent",
        ];
        if o.keys().any(|k| !KEYS.contains(&k.as_str())) {
            return Err(invalid("unknown manifest field"));
        }
        if o.get("schema_version").and_then(Value::as_u64) != Some(1) {
            return Err(invalid("unsupported schema_version"));
        }
        let s = |k: &str| {
            o.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("a required text field is missing"))
        };
        let id = s("id")?;
        if !name_ok(id, b"-_") {
            return Err(invalid("invalid agent id"));
        }
        let version = s("version")?;
        let parts: Vec<&str> = version.split('.').collect();
        if parts.len() != 3
            || parts
                .iter()
                .any(|p| p.is_empty() || p.len() > 9 || !p.bytes().all(|b| b.is_ascii_digit()))
        {
            return Err(invalid("version must be MAJOR.MINOR.PATCH"));
        }
        let kind = match s("kind")? {
            "permanent" => Kind::Permanent,
            "temporary" => Kind::Temporary,
            _ => return Err(invalid("unknown kind")),
        };
        let objective = s("objective")?;
        if objective.is_empty()
            || objective.chars().count() > 500
            || objective.chars().any(char::is_control)
        {
            return Err(invalid("objective must be 1 to 500 plain characters"));
        }
        let list = |k: &str, min: usize, dots: bool| -> Result<Vec<String>, JarvisError> {
            let a = o
                .get(k)
                .and_then(Value::as_array)
                .ok_or_else(|| invalid("a required list is missing"))?;
            if a.len() < min || a.len() > 32 {
                return Err(invalid("a list has the wrong size"));
            }
            a.iter()
                .map(|x| {
                    x.as_str()
                        .filter(|t| {
                            if dots {
                                name_ok(t, b"._")
                            } else {
                                !t.is_empty() && t.len() <= 64 && !t.chars().any(char::is_control)
                            }
                        })
                        .map(str::to_owned)
                        .ok_or_else(|| invalid("a list entry is not valid"))
                })
                .collect()
        };
        let tools = list("tools", 1, true)?;
        let context_scope = list("context_scope", 0, false)?;
        let budget = o
            .get("budget_calls")
            .and_then(Value::as_u64)
            .filter(|b| *b <= MAX_BUDGET_CALLS)
            .ok_or_else(|| invalid("budget_calls must be 0 to 10000"))?;
        let expires = match o.get("expires_at_ms") {
            None | Some(Value::Null) => None,
            Some(x) => Some(
                x.as_i64()
                    .ok_or_else(|| invalid("expires_at_ms must be a number"))?,
            ),
        };
        if (kind == Kind::Temporary) != expires.is_some() {
            return Err(invalid(
                "a temporary agent needs an expiry and a permanent one has none",
            ));
        }
        let parent = match o.get("parent") {
            None | Some(Value::Null) => None,
            Some(p) => Some(
                p.as_str()
                    .filter(|p| name_ok(p, b"-_"))
                    .ok_or_else(|| invalid("invalid parent id"))?
                    .to_owned(),
            ),
        };
        Ok(Self {
            id: id.into(),
            version: version.into(),
            kind,
            profile: s("profile")?.into(),
            objective: objective.into(),
            tools,
            context_scope,
            budget_calls: u32::try_from(budget).unwrap_or(u32::MAX),
            expires_at_ms: expires,
            parent,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub id: String,
    pub kind: Kind,
    pub profile: String,
    pub tools: BTreeSet<String>,
    pub context_scope: BTreeSet<String>,
    pub budget_total: u32,
    pub budget_used: u32,
    pub expires_at_ms: Option<i64>,
    pub parent: Option<String>,
    pub depth: u32,
    pub active: bool,
}

pub struct Agents<'a> {
    store: &'a Store,
    policy: Policy,
}

fn set_of(json: &str) -> BTreeSet<String> {
    serde_json::from_str::<Vec<String>>(json)
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn load(tx: &Transaction<'_>, id: &str) -> rusqlite::Result<Option<Agent>> {
    tx.query_row(
        "SELECT kind, profile, tools, context_scope, budget_total, budget_used, expires_at, parent, depth, state FROM agents WHERE id = ?1",
        params![id],
        |r| {
            let kind: String = r.get(0)?;
            let state: String = r.get(9)?;
            Ok(Agent {
                id: id.into(),
                kind: if kind == "permanent" { Kind::Permanent } else { Kind::Temporary },
                profile: r.get(1)?,
                tools: set_of(&r.get::<_, String>(2)?),
                context_scope: set_of(&r.get::<_, String>(3)?),
                budget_total: r.get(4)?,
                budget_used: r.get(5)?,
                expires_at_ms: r.get(6)?,
                parent: r.get(7)?,
                depth: r.get(8)?,
                active: state == "ACTIVE",
            })
        },
    )
    .optional()
}

fn expired(a: &Agent, now: i64) -> bool {
    a.expires_at_ms.is_some_and(|e| now >= e)
}

impl<'a> Agents<'a> {
    pub fn new(store: &'a Store, policy: Policy) -> Self {
        Self { store, policy }
    }

    pub(crate) fn store(&self) -> &Store {
        self.store
    }

    pub fn create(&self, m: &Manifest, now_ms: i64) -> Result<Agent, JarvisError> {
        let profile = profiles()
            .into_iter()
            .find(|p| p.name == m.profile)
            .ok_or_else(|| invalid("unknown profile"))?;
        if let Some(e) = m.expires_at_ms {
            if e <= now_ms || e - now_ms > self.policy.max_ttl_ms {
                return Err(invalid(
                    "expiry must be in the future and within the policy lifetime",
                ));
            }
        }
        let tools: BTreeSet<String> = m.tools.iter().cloned().collect();
        // Everything asked for must be inside profile and policy; nothing is silently widened or dropped.
        if tools
            .iter()
            .any(|t| !profile.tools.contains(&t.as_str()) || !self.policy.allowed_tools.contains(t))
        {
            return Err(denied(
                "a requested tool is outside the profile or the policy",
            ));
        }
        let context: BTreeSet<String> = m.context_scope.iter().cloned().collect();
        self.store.write(|tx| {
            if load(tx, &m.id)?.is_some() {
                return Ok(Err(invalid("agent id already exists")));
            }
            let mut depth = 0;
            if let Some(pid) = &m.parent {
                let Some(p) = load(tx, pid)?.filter(|p| p.active && !expired(p, now_ms)) else {
                    return Ok(Err(invalid("no such active parent")));
                };
                depth = p.depth + 1;
                if depth > self.policy.max_depth {
                    return Ok(Err(exhausted("delegation is too deep")));
                }
                if let (Some(pe), Some(ce)) = (p.expires_at_ms, m.expires_at_ms) {
                    if ce > pe {
                        return Ok(Err(invalid("a child cannot outlive its parent")));
                    }
                }
                if m.expires_at_ms.is_none() && p.expires_at_ms.is_some() {
                    return Ok(Err(invalid("a child cannot outlive its parent")));
                }
                if !tools.is_subset(&p.tools) || !context.is_subset(&p.context_scope) {
                    return Ok(Err(denied("a child cannot hold more than its parent")));
                }
                let kids: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM agents WHERE parent = ?1 AND state = 'ACTIVE' AND (expires_at IS NULL OR expires_at > ?2)",
                    params![pid, now_ms],
                    |r| r.get(0),
                )?;
                if kids >= i64::from(self.policy.max_children) {
                    return Ok(Err(exhausted("too many children")));
                }
                if p.budget_total - p.budget_used < m.budget_calls {
                    return Ok(Err(exhausted("the parent has too little budget left")));
                }
            }
            let live: i64 = tx.query_row(
                "SELECT COUNT(*) FROM agents WHERE state = 'ACTIVE' AND (expires_at IS NULL OR expires_at > ?1)",
                params![now_ms],
                |r| r.get(0),
            )?;
            if live >= i64::from(self.policy.max_live) {
                return Ok(Err(exhausted("too many live agents")));
            }
            if let Some(pid) = &m.parent {
                tx.execute("UPDATE agents SET budget_used = budget_used + ?2 WHERE id = ?1", params![pid, m.budget_calls])?;
            }
            tx.execute(
                "INSERT INTO agents(id, manifest_version, kind, profile, objective, tools, context_scope, budget_total, expires_at, parent, depth, state, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,'ACTIVE',?12)",
                params![
                    m.id,
                    m.version,
                    m.kind.db(),
                    m.profile,
                    m.objective,
                    serde_json::to_string(&tools).unwrap_or_default(),
                    serde_json::to_string(&context).unwrap_or_default(),
                    m.budget_calls,
                    m.expires_at_ms,
                    m.parent,
                    depth,
                    now_ms
                ],
            )?;
            Ok(Ok(load(tx, &m.id)?.expect("just inserted")))
        })?
    }

    pub fn get(&self, id: &str, now_ms: i64) -> Result<Agent, JarvisError> {
        let a = self
            .store
            .write(|tx| load(tx, id))?
            .ok_or_else(|| invalid("no such agent"))?;
        if expired(&a, now_ms) {
            return Err(JarvisError::new(
                ErrorCode::DeadlineExceeded,
                "the agent has expired",
            ));
        }
        Ok(a)
    }

    /// May this agent call this tool now? Counts the call against its budget when it may.
    pub fn authorize(&self, id: &str, tool: &str, now_ms: i64) -> Result<(), JarvisError> {
        self.store.write(|tx| {
            let Some(a) = load(tx, id)? else {
                return Ok(Err(invalid("no such agent")));
            };
            if !a.active {
                return Ok(Err(denied("the agent is retired")));
            }
            if expired(&a, now_ms) {
                return Ok(Err(JarvisError::new(
                    ErrorCode::DeadlineExceeded,
                    "the agent has expired",
                )));
            }
            if !a.tools.contains(tool) {
                return Ok(Err(denied("this agent does not hold that tool")));
            }
            if a.budget_used >= a.budget_total {
                return Ok(Err(exhausted("the agent's call budget is spent")));
            }
            tx.execute(
                "UPDATE agents SET budget_used = budget_used + 1 WHERE id = ?1",
                params![id],
            )?;
            Ok(Ok(()))
        })?
    }

    /// Retire an agent and everything delegated from it. Returns how many were retired now.
    pub fn retire(&self, id: &str) -> Result<usize, JarvisError> {
        self.store.write(|tx| {
            if load(tx, id)?.is_none() {
                return Ok(Err(invalid("no such agent")));
            }
            let mut n = 0;
            let mut frontier = vec![id.to_string()];
            while let Some(cur) = frontier.pop() {
                n += tx.execute(
                    "UPDATE agents SET state = 'RETIRED' WHERE id = ?1 AND state = 'ACTIVE'",
                    params![cur],
                )?;
                let mut q = tx.prepare("SELECT id FROM agents WHERE parent = ?1")?;
                let kids: Vec<String> = q
                    .query_map(params![cur], |r| r.get(0))?
                    .collect::<Result<_, _>>()?;
                frontier.extend(kids);
            }
            Ok(Ok(n))
        })?
    }
}

//! Autonomy and emergency control (M7, REQ-AUTONOMY-001/002/003).
//! Effective autonomy is the lowest of four ceilings (global, agent, tool, context); an unset
//! ceiling is the strictest. Risk is computed from the action itself, and the rules for what
//! runs without a person are fixed in code, so no agent can loosen them. The emergency
//! controller does not depend on any worker: it records safe mode first, then stops what it can
//! within a deadline and gives up on what hangs.

mod emergency;

pub use emergency::{Emergency, Report, Revoker, Stoppable};

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const OWNER: &str = "owner";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Observation only.
    L0,
    /// Advice only.
    L1,
    /// Assisted: every action needs approval.
    L2,
    /// Conditional: low risk runs by itself.
    L3,
    /// Goal oriented: up to moderate risk runs by itself.
    L4,
    /// Proactive, supervised: same limits as L4, and it may start work itself.
    L5,
}

impl Level {
    fn rank(self) -> i64 {
        self as i64
    }
    fn from_rank(r: i64) -> Self {
        [Self::L0, Self::L1, Self::L2, Self::L3, Self::L4, Self::L5]
            .get(usize::try_from(r).unwrap_or(0))
            .copied()
            .unwrap_or(Self::L0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Risk {
    R0,
    R1,
    R2,
    R3,
    R4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Impact {
    Low,
    Medium,
    High,
}

#[derive(Clone, Debug)]
pub struct Action {
    pub name: String,
    pub sensitive: bool,
    pub reversible: bool,
    pub impact: Impact,
    /// Sends something outside this machine.
    pub external: bool,
    pub destructive: bool,
}

impl Action {
    fn hash(&self) -> String {
        let s = format!(
            "{}|{}|{}|{:?}|{}|{}",
            self.name,
            self.sensitive,
            self.reversible,
            self.impact,
            self.external,
            self.destructive
        );
        Sha256::digest(s.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

/// Someone's yes to one exact action.
#[derive(Clone, Debug)]
pub struct Approval {
    action_hash: String,
    by: String,
    preview_shown: bool,
    step_up: bool,
}

impl Approval {
    pub fn for_action(a: &Action, by: &str, preview_shown: bool) -> Self {
        Self {
            action_hash: a.hash(),
            by: by.into(),
            preview_shown,
            step_up: false,
        }
    }
    /// The extra confirmation a critical action needs.
    pub fn with_step_up(mut self) -> Self {
        self.step_up = true;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    NeedsApproval,
    NeedsStepUp,
    Deny,
}

pub struct Governance<'a> {
    store: Option<&'a Store>,
    ceilings: Mutex<BTreeMap<(String, String), Level>>,
}

const LAYERS: [&str; 4] = ["global", "agent", "tool", "context"];

impl Governance<'static> {
    pub fn new_in_memory() -> Self {
        Self {
            store: None,
            ceilings: Mutex::new(BTreeMap::new()),
        }
    }
}

impl<'a> Governance<'a> {
    /// Load the ceilings saved in the database.
    pub fn new(store: &'a Store) -> Result<Self, JarvisError> {
        let rows: Vec<(String, String, i64)> = store.read(|c| {
            let mut st = c.prepare("SELECT layer, subject, level FROM gov_policy")?;
            let v = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>();
            v
        })?;
        let map = rows
            .into_iter()
            .map(|(l, s, v)| ((l, s), Level::from_rank(v)))
            .collect();
        Ok(Self {
            store: Some(store),
            ceilings: Mutex::new(map),
        })
    }

    /// Only the owner changes a ceiling; an agent asking is refused.
    pub fn set_ceiling(
        &self,
        layer: &str,
        subject: &str,
        level: Level,
        actor: &str,
    ) -> Result<(), JarvisError> {
        if actor != OWNER {
            return Err(JarvisError::new(
                ErrorCode::PermissionDenied,
                "only the owner changes autonomy",
            ));
        }
        if !LAYERS.contains(&layer) || subject.is_empty() || subject.len() > 200 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "layer must be global, agent, tool or context",
            ));
        }
        if let Some(s) = self.store {
            s.write(|tx| {
                tx.execute(
                    "INSERT INTO gov_policy(layer, subject, level) VALUES (?1, ?2, ?3)
                     ON CONFLICT(layer, subject) DO UPDATE SET level = ?3",
                    rusqlite::params![layer, subject, level.rank()],
                )
                .map(|_| ())
            })?;
        }
        self.ceilings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert((layer.into(), subject.into()), level);
        Ok(())
    }

    /// The lowest of the four ceilings; one that was never set counts as L0.
    pub fn effective(&self, agent: &str, tool: &str, context: &str) -> Level {
        let m = self
            .ceilings
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        [
            ("global", "*"),
            ("agent", agent),
            ("tool", tool),
            ("context", context),
        ]
        .iter()
        .map(|(l, s)| {
            m.get(&((*l).to_string(), (*s).to_string()))
                .copied()
                .unwrap_or(Level::L0)
        })
        .min()
        .unwrap_or(Level::L0)
    }

    /// R0 to R4 from sensitivity, reversibility, impact and whether it leaves the machine.
    pub fn risk_of(&self, a: &Action) -> Risk {
        let score = u32::from(a.sensitive) * 2
            + u32::from(!a.reversible) * 2
            + match a.impact {
                Impact::Low => 0,
                Impact::Medium => 1,
                Impact::High => 2,
            }
            + u32::from(a.external) * 3
            + u32::from(a.destructive) * 3;
        match score {
            0 => Risk::R0,
            1 => Risk::R1,
            2 => Risk::R2,
            3..=7 => Risk::R3,
            _ => Risk::R4,
        }
    }

    fn valid(a: &Action, ap: Option<&Approval>, risk: Risk) -> bool {
        ap.is_some_and(|p| {
            p.by == OWNER && p.action_hash == a.hash() && (risk < Risk::R3 || p.preview_shown)
        })
    }

    pub fn decide(
        &self,
        agent: &str,
        tool: &str,
        context: &str,
        a: &Action,
        ap: Option<&Approval>,
    ) -> Decision {
        let level = self.effective(agent, tool, context);
        let risk = self.risk_of(a);
        if level <= Level::L1 {
            return Decision::Deny;
        }
        let ok = Self::valid(a, ap, risk);
        match risk {
            Risk::R4 => {
                if ok && ap.is_some_and(|p| p.step_up) {
                    Decision::Allow
                } else {
                    Decision::NeedsStepUp
                }
            }
            Risk::R3 => {
                if ok {
                    Decision::Allow
                } else {
                    Decision::NeedsApproval
                }
            }
            Risk::R2 if level >= Level::L4 => Decision::Allow,
            Risk::R0 | Risk::R1 if level >= Level::L3 => Decision::Allow,
            _ => {
                if ok {
                    Decision::Allow
                } else {
                    Decision::NeedsApproval
                }
            }
        }
    }

    /// Run `f` only when the decision is `Allow`.
    pub fn dispatch(
        &self,
        agent: &str,
        tool: &str,
        context: &str,
        a: &Action,
        ap: Option<&Approval>,
        f: impl FnOnce(),
    ) -> Decision {
        let d = self.decide(agent, tool, context, a, ap);
        if d == Decision::Allow {
            f();
        }
        d
    }
}

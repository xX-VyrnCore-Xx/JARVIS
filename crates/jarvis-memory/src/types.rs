//! The nine memory types and what each one carries: a schema, who may write it, how long it is
//! kept and the least sensitivity it is stored with (REQ-MEMORY-001).

const DAY: i64 = 86_400_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sensitivity {
    Normal = 0,
    Sensitive = 1,
}

impl Sensitivity {
    pub(crate) fn from_rank(r: i64) -> Self {
        if r >= 1 {
            Self::Sensitive
        } else {
            Self::Normal
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Writers {
    /// Only the owner.
    Owner,
    /// The owner anywhere, an agent only in its own scope.
    OwnerOrAgent,
}

#[derive(Clone, Copy, Debug)]
pub struct Meta {
    /// What an entry of this type holds.
    pub schema: &'static str,
    pub writers: Writers,
    /// How long an entry is kept; `None` means until the owner deletes or replaces it.
    pub retention_ms: Option<i64>,
    pub min_sensitivity: Sensitivity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemType {
    Working,
    ShortTerm,
    Episodic,
    Semantic,
    Procedural,
    Personal,
    Prospective,
    Identity,
    Knowledge,
}

impl MemType {
    pub const ALL: [MemType; 9] = [
        Self::Working,
        Self::ShortTerm,
        Self::Episodic,
        Self::Semantic,
        Self::Procedural,
        Self::Personal,
        Self::Prospective,
        Self::Identity,
        Self::Knowledge,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::ShortTerm => "short_term",
            Self::Episodic => "episodic",
            Self::Semantic => "semantic",
            Self::Procedural => "procedural",
            Self::Personal => "personal",
            Self::Prospective => "prospective",
            Self::Identity => "identity",
            Self::Knowledge => "knowledge",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == s)
    }

    pub fn meta(self) -> Meta {
        let (schema, writers, days, min) = match self {
            Self::Working => (
                "current task context: text",
                Writers::OwnerOrAgent,
                Some(1),
                Sensitivity::Normal,
            ),
            Self::ShortTerm => (
                "recent exchange: text",
                Writers::OwnerOrAgent,
                Some(7),
                Sensitivity::Normal,
            ),
            Self::Episodic => (
                "event: what happened, when, where",
                Writers::OwnerOrAgent,
                Some(365),
                Sensitivity::Normal,
            ),
            Self::Semantic => (
                "fact or preference: statement",
                Writers::OwnerOrAgent,
                None,
                Sensitivity::Normal,
            ),
            Self::Procedural => (
                "how to do something: ordered steps",
                Writers::OwnerOrAgent,
                None,
                Sensitivity::Normal,
            ),
            Self::Personal => (
                "fact about the owner: statement",
                Writers::Owner,
                None,
                Sensitivity::Sensitive,
            ),
            Self::Prospective => (
                "something to do later: intent and when",
                Writers::OwnerOrAgent,
                Some(365),
                Sensitivity::Normal,
            ),
            Self::Identity => (
                "who the assistant or owner is: statement",
                Writers::Owner,
                None,
                Sensitivity::Sensitive,
            ),
            Self::Knowledge => (
                "cited fact from a source: statement",
                Writers::OwnerOrAgent,
                None,
                Sensitivity::Normal,
            ),
        };
        Meta {
            schema,
            writers,
            retention_ms: days.map(|d| d * DAY),
            min_sensitivity: min,
        }
    }
}

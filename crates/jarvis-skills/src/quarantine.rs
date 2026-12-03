use crate::{denied, invalid, plain, sha_ok, tx, OWNER};
use jarvis_contracts::JarvisError;
use jarvis_store::Store;
use jarvis_tools::{Executor, Manifest, Registry, Status};
use rusqlite::{params, OptionalExtension};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Quarantined,
    Active,
    Rejected,
}

impl State {
    fn parse(s: &str) -> Self {
        match s {
            "ACTIVE" => Self::Active,
            "REJECTED" => Self::Rejected,
            _ => Self::Quarantined,
        }
    }
}

pub struct Quarantine<'a> {
    store: &'a Store,
}

struct Row {
    proposer: String,
    source: String,
    state: State,
    review_ok: Option<bool>,
    review_hash: Option<String>,
    test_passed: Option<bool>,
    test_hash: Option<String>,
}

fn load(t: &rusqlite::Transaction<'_>, id: &str) -> rusqlite::Result<Option<Row>> {
    t.query_row(
        "SELECT proposed_by, source_sha256, state, review_ok, review_hash, test_passed, test_hash
         FROM tool_candidates WHERE id=?1",
        [id],
        |r| {
            Ok(Row {
                proposer: r.get(0)?,
                source: r.get(1)?,
                state: State::parse(&r.get::<_, String>(2)?),
                review_ok: r.get::<_, Option<i64>>(3)?.map(|v| v == 1),
                review_hash: r.get(4)?,
                test_passed: r.get::<_, Option<i64>>(5)?.map(|v| v == 1),
                test_hash: r.get(6)?,
            })
        },
    )
    .optional()
}

impl<'a> Quarantine<'a> {
    pub fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// Put a new tool in quarantine. The manifest is fixed from now on: only the source hash can
    /// change (`revise`), so activation can never carry more privilege than was submitted.
    pub fn submit(
        &self,
        manifest: &str,
        source_sha256: &str,
        proposer: &str,
        registry: &Registry,
        now: i64,
    ) -> Result<(), JarvisError> {
        let m = Manifest::parse(manifest)?;
        if m.status != Status::Planned {
            return Err(invalid("a candidate must be declared planned"));
        }
        if !sha_ok(source_sha256) || !plain(proposer, 64) {
            return Err(invalid("invalid source hash or proposer"));
        }
        if registry.manifests().iter().any(|x| x.id == m.id) {
            return Err(invalid("tool id is already in the catalog"));
        }
        tx(self.store, |t| {
            if load(t, &m.id)?.is_some() {
                return Ok(Err(invalid("tool is already a candidate")));
            }
            t.execute(
                "INSERT INTO tool_candidates(id, manifest, source_sha256, proposed_by, state, created_at)
                 VALUES(?1,?2,?3,?4,'QUARANTINED',?5)",
                params![m.id, manifest, source_sha256, proposer, now],
            )?;
            Ok(Ok(()))
        })
    }

    pub fn state(&self, id: &str) -> Result<Option<State>, JarvisError> {
        self.store.read(|c| {
            c.query_row("SELECT state FROM tool_candidates WHERE id=?1", [id], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map(|s| s.map(|s| State::parse(&s)))
        })
    }

    /// Record a review. The reviewer is not the proposer, and the hash is the source reviewed.
    pub fn review(
        &self,
        id: &str,
        reviewer: &str,
        ok: bool,
        source_sha256: &str,
        _now: i64,
    ) -> Result<(), JarvisError> {
        tx(self.store, |t| {
            let Some(r) = load(t, id)? else {
                return Ok(Err(invalid("unknown candidate")));
            };
            if r.state != State::Quarantined {
                return Ok(Err(denied("candidate is not in quarantine")));
            }
            if !plain(reviewer, 64) || reviewer == r.proposer {
                return Ok(Err(denied("the proposer cannot review their own tool")));
            }
            if source_sha256 != r.source {
                return Ok(Err(invalid("review is of a different source")));
            }
            t.execute(
                "UPDATE tool_candidates SET reviewer=?2, review_ok=?3, review_hash=?4 WHERE id=?1",
                params![id, reviewer, i64::from(ok), source_sha256],
            )?;
            Ok(Ok(()))
        })
    }

    /// Record the result of the core's own test run of this exact source.
    pub fn record_test(
        &self,
        id: &str,
        passed: bool,
        source_sha256: &str,
        _now: i64,
    ) -> Result<(), JarvisError> {
        tx(self.store, |t| {
            let Some(r) = load(t, id)? else {
                return Ok(Err(invalid("unknown candidate")));
            };
            if r.state != State::Quarantined {
                return Ok(Err(denied("candidate is not in quarantine")));
            }
            if source_sha256 != r.source {
                return Ok(Err(invalid("test is of a different source")));
            }
            t.execute(
                "UPDATE tool_candidates SET test_passed=?2, test_hash=?3 WHERE id=?1",
                params![id, i64::from(passed), source_sha256],
            )?;
            Ok(Ok(()))
        })
    }

    /// The source changed: review, test and approval are void and the tool is quarantined again.
    pub fn revise(&self, id: &str, source_sha256: &str, _now: i64) -> Result<(), JarvisError> {
        if !sha_ok(source_sha256) {
            return Err(invalid("invalid source hash"));
        }
        tx(self.store, |t| {
            let Some(r) = load(t, id)? else {
                return Ok(Err(invalid("unknown candidate")));
            };
            if r.state == State::Rejected {
                return Ok(Err(denied("candidate was rejected")));
            }
            t.execute(
                "UPDATE tool_candidates SET source_sha256=?2, state='QUARANTINED', reviewer=NULL,
                 review_ok=NULL, review_hash=NULL, test_passed=NULL, test_hash=NULL,
                 approved_by=NULL, decided_at=NULL WHERE id=?1",
                params![id, source_sha256],
            )?;
            Ok(Ok(()))
        })
    }

    /// Owner only; needs an accepted review and a passing test, both of the current source.
    pub fn approve(&self, id: &str, approver: &str, now: i64) -> Result<(), JarvisError> {
        tx(self.store, |t| {
            let Some(r) = load(t, id)? else {
                return Ok(Err(invalid("unknown candidate")));
            };
            if approver != OWNER {
                return Ok(Err(denied("only the owner approves a tool")));
            }
            if r.state != State::Quarantined {
                return Ok(Err(denied("candidate is not in quarantine")));
            }
            if r.review_ok != Some(true) || r.review_hash.as_deref() != Some(r.source.as_str()) {
                return Ok(Err(denied("not reviewed and accepted")));
            }
            if r.test_passed != Some(true) || r.test_hash.as_deref() != Some(r.source.as_str()) {
                return Ok(Err(denied("not tested: no passing test of this source")));
            }
            t.execute(
                "UPDATE tool_candidates SET state='ACTIVE', approved_by=?2, decided_at=?3 WHERE id=?1",
                params![id, approver, now],
            )?;
            Ok(Ok(()))
        })
    }

    pub fn reject(&self, id: &str, by: &str, now: i64) -> Result<(), JarvisError> {
        tx(self.store, |t| {
            if load(t, id)?.is_none() {
                return Ok(Err(invalid("unknown candidate")));
            }
            if by != OWNER {
                return Ok(Err(denied("only the owner rejects a tool")));
            }
            t.execute(
                "UPDATE tool_candidates SET state='REJECTED', decided_at=?2 WHERE id=?1",
                params![id, now],
            )?;
            Ok(Ok(()))
        })
    }

    /// Register an approved tool, exactly as submitted, with its executor.
    pub fn activate_into(
        &self,
        id: &str,
        registry: &mut Registry,
        exec: Arc<dyn Executor>,
    ) -> Result<(), JarvisError> {
        let (state, text): (Option<String>, Option<String>) = self.store.read(|c| {
            c.query_row(
                "SELECT state, manifest FROM tool_candidates WHERE id=?1",
                [id],
                |r| Ok((Some(r.get(0)?), Some(r.get(1)?))),
            )
            .optional()
            .map(|o| o.unwrap_or((None, None)))
        })?;
        let (Some(state), Some(text)) = (state, text) else {
            return Err(invalid("unknown candidate"));
        };
        if State::parse(&state) != State::Active {
            return Err(denied("tool is not approved"));
        }
        let mut m = Manifest::parse(&text)?;
        m.status = Status::Implemented;
        registry.register(m, Some(exec))
    }
}

//! Learning (M7, REQ-LEARNING-001/002/003). A strategy is a versioned, deterministic function
//! (a prompt, a retrieval setting or a routing rule). A candidate is judged on a held-out split
//! against the strategy now in force and is blocked by any regression; each evaluation is recorded
//! with the dataset hash and configuration so it can be reproduced; and a candidate becomes active
//! only after a clean test, the owner's approval (never the proposer's) and an explicit step that
//! can be undone. Nothing here changes privileges or security controls: those are not strategy kinds.

#![allow(clippy::needless_question_mark)]

use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_store::Store;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub const OWNER: &str = "owner";
const MAX_CASES: usize = 10_000;

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}
fn denied(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::PermissionDenied, m)
}

fn sha(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Case {
    pub input: String,
    pub expected: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    Train,
    Validation,
    Test,
    All,
}

impl Split {
    fn name(self) -> &'static str {
        match self {
            Self::Train => "train",
            Self::Validation => "validation",
            Self::Test => "test",
            Self::All => "all",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        [Self::Train, Self::Validation, Self::Test, Self::All]
            .into_iter()
            .find(|x| x.name() == s)
    }
    /// 70% train, 20% validation, 10% test, by the hash of the input, so a case always lands in
    /// the same split and the three never overlap.
    fn of(input: &str) -> Self {
        match Sha256::digest(input.as_bytes())[0] % 10 {
            0..=6 => Self::Train,
            7 | 8 => Self::Validation,
            _ => Self::Test,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Prompt,
    Retrieval,
    Routing,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "prompt" => Some(Self::Prompt),
            "retrieval" => Some(Self::Retrieval),
            "routing" => Some(Self::Routing),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Prompt => "prompt",
            Self::Retrieval => "retrieval",
            Self::Routing => "routing",
        }
    }
}

#[derive(Debug)]
pub struct Dataset {
    pub id: String,
    pub name: String,
    pub version: u32,
    pub sha256: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct EvalRow {
    pub passed: usize,
    pub total: usize,
    pub regressions: usize,
}

type Strategy = Box<dyn Fn(&str) -> String + Send + Sync>;

/// The strategies this process can run, by name and version.
#[derive(Default)]
pub struct Registry(HashMap<(String, u32), Strategy>);

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn add(&mut self, name: &str, version: u32, f: Strategy) {
        self.0.insert((name.to_string(), version), f);
    }
}

pub struct Learning<'a> {
    store: &'a Store,
    reg: Registry,
}

fn enc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}
fn dec(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some(x) => o.push(x),
                None => {}
            }
        } else {
            o.push(c);
        }
    }
    o
}
fn pack(cases: &[Case]) -> String {
    cases
        .iter()
        .map(|c| format!("{}\t{}", enc(&c.input), enc(&c.expected)))
        .collect::<Vec<_>>()
        .join("\n")
}
fn unpack(s: &str) -> Vec<Case> {
    s.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(a, b)| Case {
            input: dec(a),
            expected: dec(b),
        })
        .collect()
}

impl<'a> Learning<'a> {
    pub fn new(store: &'a Store, reg: Registry) -> Self {
        Self { store, reg }
    }

    /// Opt in or out of collecting something (`outcomes`, `demonstration:<scope>`, ...).
    pub fn consent(&self, scope: &str, granted: bool, now: i64) -> Result<(), JarvisError> {
        if scope.is_empty() || scope.len() > 100 {
            return Err(invalid("a consent scope is required"));
        }
        self.store.write(|tx| {
            tx.execute(
                "INSERT INTO learn_consent(scope, granted, at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(scope) DO UPDATE SET granted = ?2, at = ?3",
                params![scope, i64::from(granted), now],
            )
            .map(|_| ())
        })
    }

    fn consented(&self, scope: &str) -> Result<bool, JarvisError> {
        self.store.read(|c| {
            Ok(c.query_row(
                "SELECT granted FROM learn_consent WHERE scope = ?1",
                [scope],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .unwrap_or(0)
                == 1)
        })
    }

    /// Watching a demonstration needs explicit permission for that scope.
    pub fn observe_demonstration(&self, scope: &str, _now: i64) -> Result<(), JarvisError> {
        if self.consented(&format!("demonstration:{scope}"))? {
            Ok(())
        } else {
            Err(denied(
                "a demonstration may be observed only with explicit permission",
            ))
        }
    }

    /// Store a dataset as the next version of `name`. The same content again is not a new version.
    pub fn add_dataset(
        &self,
        name: &str,
        scope: &str,
        cases: &[Case],
        now: i64,
    ) -> Result<Dataset, JarvisError> {
        if !self.consented(scope)? {
            return Err(denied("nothing is collected without opt-in"));
        }
        if name.is_empty() || name.len() > 100 || cases.is_empty() || cases.len() > MAX_CASES {
            return Err(invalid("a name and 1 to 10000 cases are required"));
        }
        for c in cases {
            if [&c.input, &c.expected]
                .iter()
                .any(|t| !jarvis_privacy::patterns::secret_spans(t).is_empty())
            {
                return Err(invalid(
                    "a case looks like it holds a secret and was not stored",
                ));
            }
        }
        let body = pack(cases);
        let hash = sha(&[&body]);
        self.store.write(|tx| {
            let hit: Option<(String, i64)> = tx
                .query_row("SELECT id, version FROM learn_datasets WHERE name = ?1 AND sha256 = ?2", params![name, hash], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let id = format!("ds-{}", &hash[..16]);
            let version = if let Some((_, v)) = hit {
                v
            } else {
                let v: i64 = tx.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM learn_datasets WHERE name = ?1", [name], |r| r.get(0))?;
                tx.execute(
                    "INSERT OR IGNORE INTO learn_datasets(id, name, version, sha256, cases, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, name, v, hash, body, now],
                )?;
                v
            };
            Ok(Dataset { id, name: name.to_string(), version: u32::try_from(version).unwrap_or(0), sha256: hash.clone() })
        })
    }

    pub fn split(&self, dataset: &str, which: Split) -> Result<Vec<Case>, JarvisError> {
        let body: String = self
            .store
            .read(|c| {
                Ok(c.query_row(
                    "SELECT cases FROM learn_datasets WHERE id = ?1",
                    [dataset],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
            })?
            .ok_or_else(|| invalid("no such dataset"))?;
        Ok(unpack(&body)
            .into_iter()
            .filter(|c| which == Split::All || Split::of(&c.input) == which)
            .collect())
    }

    fn run(
        &self,
        name: &str,
        version: u32,
        cases: &[Case],
        baseline: Option<u32>,
    ) -> Result<EvalRow, JarvisError> {
        let f = self
            .reg
            .0
            .get(&(name.to_string(), version))
            .ok_or_else(|| invalid("that strategy version is not available"))?;
        let base = match baseline {
            Some(b) => Some(
                self.reg
                    .0
                    .get(&(name.to_string(), b))
                    .ok_or_else(|| invalid("the baseline version is not available"))?,
            ),
            None => None,
        };
        let (mut passed, mut regressions) = (0, 0);
        for c in cases {
            let ok = f(&c.input) == c.expected;
            passed += usize::from(ok);
            if !ok && base.is_some_and(|b| b(&c.input) == c.expected) {
                regressions += 1;
            }
        }
        Ok(EvalRow {
            passed,
            total: cases.len(),
            regressions,
        })
    }

    /// Run a strategy on a split and record the result with the dataset hash and configuration.
    /// `baseline` is the version to compare against for regressions.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        &self,
        name: &str,
        version: u32,
        dataset: &str,
        which: Split,
        config: &str,
        baseline: Option<u32>,
        now: i64,
    ) -> Result<String, JarvisError> {
        let cases = self.split(dataset, which)?;
        let row = self.run(name, version, &cases, baseline)?;
        let dsha: String = self.store.read(|c| {
            Ok(c.query_row(
                "SELECT sha256 FROM learn_datasets WHERE id = ?1",
                [dataset],
                |r| r.get::<_, String>(0),
            )?)
        })?;
        let csha = sha(&[config]);
        let id = format!(
            "ev-{}",
            &sha(&[
                name,
                &version.to_string(),
                &dsha,
                which.name(),
                &csha,
                &baseline.map_or(String::new(), |b| b.to_string())
            ])[..16]
        );
        self.store.write(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO learn_evals(id, strategy, version, dataset_sha, split, config, config_sha, passed, total, regressions, baseline, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![id, name, version, dsha, which.name(), config, csha, row.passed as i64, row.total as i64, row.regressions as i64, baseline, now],
            )
            .map(|_| ())
        })?;
        Ok(id)
    }

    pub fn eval(&self, id: &str) -> Result<EvalRow, JarvisError> {
        self.store
            .read(|c| {
                Ok(c.query_row(
                    "SELECT passed, total, regressions FROM learn_evals WHERE id = ?1",
                    [id],
                    |r| {
                        Ok(EvalRow {
                            passed: r.get::<_, i64>(0)? as usize,
                            total: r.get::<_, i64>(1)? as usize,
                            regressions: r.get::<_, i64>(2)? as usize,
                        })
                    },
                )
                .optional()?)
            })?
            .ok_or_else(|| invalid("no such evaluation"))
    }

    /// Recompute an evaluation from the stored dataset, split and baseline and return the numbers.
    pub fn reproduce(&self, id: &str) -> Result<EvalRow, JarvisError> {
        let (name, version, dsha, split, baseline): (String, u32, String, String, Option<u32>) = self
            .store
            .read(|c| {
                Ok(c.query_row("SELECT strategy, version, dataset_sha, split, baseline FROM learn_evals WHERE id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })
                .optional()?)
            })?
            .ok_or_else(|| invalid("no such evaluation"))?;
        let body: String = self.store.read(|c| {
            Ok(c.query_row(
                "SELECT cases FROM learn_datasets WHERE sha256 = ?1 LIMIT 1",
                [&dsha],
                |r| r.get::<_, String>(0),
            )?)
        })?;
        let which = Split::parse(&split).ok_or_else(|| invalid("unknown split"))?;
        let cases: Vec<Case> = unpack(&body)
            .into_iter()
            .filter(|c| which == Split::All || Split::of(&c.input) == which)
            .collect();
        self.run(&name, version, &cases, baseline)
    }

    /// Fine-tuning needs a compatible local model and hardware, or authorized external compute.
    pub fn fine_tune(&self, _model: &str, _dataset: &str) -> Result<(), JarvisError> {
        Err(JarvisError::new(
            ErrorCode::CapabilityUnavailable,
            "no compatible model or authorized compute is configured",
        ))
    }

    /// Register a candidate. Only the three strategy kinds exist; nothing here can name a privilege.
    pub fn propose(
        &self,
        name: &str,
        version: u32,
        kind: Kind,
        config: &str,
        proposer: &str,
        _now: i64,
    ) -> Result<(), JarvisError> {
        if name.is_empty()
            || name.len() > 100
            || proposer.is_empty()
            || !self.reg.0.contains_key(&(name.to_string(), version))
        {
            return Err(invalid(
                "a registered strategy name and version and a proposer are required",
            ));
        }
        self.store.write(|tx| {
            let n = tx.execute(
                "INSERT OR IGNORE INTO learn_strategies(name, version, kind, config, proposer, state) VALUES (?1, ?2, ?3, ?4, ?5, 'candidate')",
                params![name, version, kind.name(), config, proposer],
            )?;
            Ok(if n == 1 { Ok(()) } else { Err(invalid("that version already exists")) })
        })?
    }

    /// Mark a candidate as tested: its evaluation must show no regression.
    pub fn record_test(&self, name: &str, version: u32, eval: &str) -> Result<(), JarvisError> {
        let row = self.eval(eval)?;
        let owns: bool = self.store.read(|c| {
            Ok(c.query_row(
                "SELECT 1 FROM learn_evals WHERE id = ?1 AND strategy = ?2 AND version = ?3",
                params![eval, name, version],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
        })?;
        if !owns || row.total == 0 || row.regressions > 0 {
            return Err(invalid(
                "the evaluation must be of this version, non-empty and without regressions",
            ));
        }
        self.store.write(|tx| {
            let n = tx.execute("UPDATE learn_strategies SET tested_eval = ?3 WHERE name = ?1 AND version = ?2 AND state = 'candidate'", params![name, version, eval])?;
            Ok(if n == 1 { Ok(()) } else { Err(invalid("no such candidate")) })
        })?
    }

    /// The owner approves a tested candidate that somebody else proposed.
    pub fn approve(
        &self,
        name: &str,
        version: u32,
        approver: &str,
        _now: i64,
    ) -> Result<(), JarvisError> {
        if approver != OWNER {
            return Err(denied("only the owner approves"));
        }
        self.store.write(|tx| {
            let row: Option<(String, Option<String>, String)> = tx
                .query_row("SELECT proposer, tested_eval, state FROM learn_strategies WHERE name = ?1 AND version = ?2", params![name, version], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let Some((proposer, tested, state)) = row else { return Ok(Err(invalid("no such candidate"))) };
            if proposer == approver || tested.is_none() || state != "candidate" {
                return Ok(Err(denied("a candidate needs a clean test and an approver other than its proposer")));
            }
            tx.execute("UPDATE learn_strategies SET state = 'approved', approved_by = ?3 WHERE name = ?1 AND version = ?2", params![name, version, approver])?;
            Ok(Ok(()))
        })?
    }

    /// Make an approved version the one in force; the one it replaces is kept for rollback.
    pub fn activate(&self, name: &str, version: u32, now: i64) -> Result<(), JarvisError> {
        self.store.write(|tx| {
            let state: Option<String> = tx.query_row("SELECT state FROM learn_strategies WHERE name = ?1 AND version = ?2", params![name, version], |r| r.get(0)).optional()?;
            if state.as_deref() != Some("approved") {
                return Ok(Err(denied("only an approved version can become active")));
            }
            tx.execute("UPDATE learn_strategies SET state = 'retired' WHERE name = ?1 AND state = 'active'", [name])?;
            tx.execute("UPDATE learn_strategies SET state = 'active', activated_at = ?3 WHERE name = ?1 AND version = ?2", params![name, version, now])?;
            tx.execute("INSERT INTO learn_active(name, version) VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET version = ?2", params![name, version])?;
            Ok(Ok(()))
        })?
    }

    /// The owner returns to the version that was in force before the current one.
    pub fn rollback(&self, name: &str, actor: &str, _now: i64) -> Result<(), JarvisError> {
        if actor != OWNER {
            return Err(denied("only the owner rolls back"));
        }
        self.store.write(|tx| {
            let prev: Option<i64> = tx
                .query_row("SELECT version FROM learn_strategies WHERE name = ?1 AND state = 'retired' ORDER BY activated_at DESC, version DESC LIMIT 1", [name], |r| r.get(0))
                .optional()?;
            let Some(prev) = prev else { return Ok(Err(invalid("there is no earlier version to return to"))) };
            tx.execute("UPDATE learn_strategies SET state = 'rolled_back' WHERE name = ?1 AND state = 'active'", [name])?;
            tx.execute("UPDATE learn_strategies SET state = 'active' WHERE name = ?1 AND version = ?2", params![name, prev])?;
            tx.execute("UPDATE learn_active SET version = ?2 WHERE name = ?1", params![name, prev])?;
            Ok(Ok(()))
        })?
    }

    pub fn active(&self, name: &str) -> Result<Option<u32>, JarvisError> {
        self.store.read(|c| {
            Ok(c.query_row(
                "SELECT version FROM learn_active WHERE name = ?1",
                [name],
                |r| r.get::<_, u32>(0),
            )
            .optional()?)
        })
    }
}

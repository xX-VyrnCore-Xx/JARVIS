//! A read-only view of learning (M10, "connect the engines", fifth engine). It shows what the owner
//! has consented to, which datasets and strategies exist and which strategy is in force. It never
//! shows a dataset's cases or a strategy's configuration (those can hold the owner's text). The owner
//! can allow or refuse each of a fixed list of scopes. Allowing `outcomes` starts keeping how tasks and
//! tool calls end (see `outcomes.rs`); the demonstration scope only records the choice, because no
//! collector for it is wired. Without a permission, nothing may ever be stored.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};

/// The only scopes the owner can allow from the window. Everything is refused until chosen.
const SCOPES: [(&str, &str); 2] = [
    (
        "outcomes",
        "Learn from the outcome of tasks (what worked and what failed)",
    ),
    (
        "demonstration:general",
        "Learn from watching you do a task when you ask it to",
    ),
];

impl Core {
    pub fn learning_view(&self) -> Result<Value, JarvisError> {
        // Keep up with what finished since the owner allowed it (a no-op without the permission).
        let _ = self.collect_outcomes();
        let collecting = self.store.read(|c| {
            Ok(c.query_row(
                "SELECT granted FROM learn_consent WHERE scope = 'outcomes'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
                == 1)
        })?;
        let outcomes = self.outcomes_summary()?;
        self.store.read(|c| {
            let consents = c
                .prepare("SELECT scope, granted, at FROM learn_consent ORDER BY scope")?
                .query_map([], |r| {
                    Ok(json!({"scope": r.get::<_, String>(0)?, "granted": r.get::<_, i64>(1)? == 1,
                        "at": r.get::<_, i64>(2)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let datasets = c
                .prepare(
                    "SELECT name, version, substr(sha256,1,12),
                        CASE WHEN cases = '' THEN 0 ELSE length(cases) - length(replace(cases, char(10), '')) + 1 END
                     FROM learn_datasets ORDER BY name, version",
                )?
                .query_map([], |r| {
                    Ok(json!({"name": r.get::<_, String>(0)?, "version": r.get::<_, i64>(1)?,
                        "sha256": r.get::<_, String>(2)?, "cases": r.get::<_, i64>(3)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let strategies = c
                .prepare(
                    "SELECT s.name, s.version, s.kind, s.state, s.proposer, s.approved_by,
                        (a.version IS NOT NULL) FROM learn_strategies s
                     LEFT JOIN learn_active a ON a.name = s.name AND a.version = s.version
                     ORDER BY s.name, s.version",
                )?
                .query_map([], |r| {
                    Ok(json!({"name": r.get::<_, String>(0)?, "version": r.get::<_, i64>(1)?,
                        "kind": r.get::<_, String>(2)?, "state": r.get::<_, String>(3)?,
                        "proposer": r.get::<_, String>(4)?, "approved_by": r.get::<_, Option<String>>(5)?,
                        "active": r.get::<_, i64>(6)? == 1}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let evals = c
                .prepare(
                    "SELECT strategy, version, split, passed, total, regressions, at
                     FROM learn_evals ORDER BY at DESC, rowid DESC LIMIT 20",
                )?
                .query_map([], |r| {
                    Ok(json!({"strategy": r.get::<_, String>(0)?, "version": r.get::<_, i64>(1)?,
                        "split": r.get::<_, String>(2)?, "passed": r.get::<_, i64>(3)?,
                        "total": r.get::<_, i64>(4)?, "regressions": r.get::<_, i64>(5)?,
                        "at": r.get::<_, i64>(6)?}))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let scopes: Vec<Value> = SCOPES
                .iter()
                .map(|(id, label)| {
                    let granted = consents.iter().any(|c| c["scope"] == *id && c["granted"] == true);
                    json!({"scope": id, "label": label, "granted": granted})
                })
                .collect();
            Ok(json!({
                "scopes": scopes,
                "collecting": collecting,
                "outcomes": outcomes,
                "reason": if collecting {
                    "only how tasks and tool calls ended is kept, from the moment you allowed it: no text, path or content"
                } else {
                    "nothing is collected: allow a source above to start, and only what happens after that is kept"
                },
                "consents": consents, "datasets": datasets, "strategies": strategies, "evals": evals,
            }))
        })
    }

    /// Allow or refuse one scope. Only the fixed scopes exist.
    pub fn learning_set_consent(&self, scope: &str, granted: bool) -> Result<Value, JarvisError> {
        if !SCOPES.iter().any(|(id, _)| *id == scope) {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "unknown learning scope",
            ));
        }
        jarvis_learning::Learning::new(&self.store, jarvis_learning::Registry::new()).consent(
            scope,
            granted,
            jarvis_contracts::now_unix_ms(),
        )?;
        if scope == crate::outcomes::SCOPE {
            self.outcomes_consent_changed(granted)?;
        }
        self.learning_view()
    }
}

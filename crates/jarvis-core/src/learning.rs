//! A read-only view of learning (M10, "connect the engines", fifth engine). It shows what the owner
//! has consented to, which datasets and strategies exist and which strategy is in force. It never
//! shows a dataset's cases or a strategy's configuration (those can hold the owner's text), and it
//! changes nothing: no consent is set here and nothing is collected, because no collector is wired.

use crate::Core;
use jarvis_contracts::JarvisError;
use serde_json::{json, Value};

impl Core {
    pub fn learning_view(&self) -> Result<Value, JarvisError> {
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
            Ok(json!({
                "collecting": false,
                "reason": "nothing is collected: no part of JARVIS records outcomes or demonstrations yet",
                "consents": consents, "datasets": datasets, "strategies": strategies, "evals": evals,
            }))
        })
    }
}

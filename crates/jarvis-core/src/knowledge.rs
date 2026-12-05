//! The knowledge engine behind the daemon (M10, "connect the engines"). Folders come from
//! configuration (`knowledge.roots`); with none the engine is off and reads nothing. Indexing runs
//! only when the owner asks, and every passage handed back is marked untrusted.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_knowledge::Knowledge;
use serde_json::{json, Value};
use std::path::PathBuf;

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

const OFF: &str = "knowledge is off: set knowledge.roots to the folders JARVIS may read";

impl Core {
    /// Authorize the folders the engine may read. Each must be an existing absolute directory.
    pub fn attach_knowledge(&self, roots: &[PathBuf]) -> Result<(), JarvisError> {
        if roots.is_empty() {
            return Err(invalid(OFF));
        }
        let mut canon = Vec::new();
        for r in roots {
            if !r.is_absolute() {
                return Err(invalid("knowledge folders must be absolute paths"));
            }
            let c = std::fs::canonicalize(r)
                .ok()
                .filter(|c| c.is_dir())
                .ok_or_else(|| {
                    invalid("a knowledge folder does not exist or is not a directory")
                })?;
            canon.push(c);
        }
        *self
            .knowledge_roots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(canon);
        Ok(())
    }

    fn knowledge_roots(&self) -> Result<Vec<PathBuf>, JarvisError> {
        self.knowledge_roots
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| JarvisError::new(ErrorCode::CapabilityUnavailable, OFF))
    }

    pub fn knowledge_status(&self) -> Result<Value, JarvisError> {
        let Ok(roots) = self.knowledge_roots() else {
            return Ok(json!({"enabled": false, "reason": OFF, "folders": [], "chunks": 0}));
        };
        let chunks: i64 = self
            .store
            .read(|c| c.query_row("SELECT COUNT(*) FROM kn_chunks", [], |r| r.get(0)))?;
        let folders: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
        Ok(json!({"enabled": true, "folders": folders, "chunks": chunks}))
    }

    /// Owner action: bring the index in line with the authorized folders.
    pub fn knowledge_sync(&self) -> Result<Value, JarvisError> {
        let roots = self.knowledge_roots()?;
        let r = Knowledge::new(&self.store, &roots).sync(jarvis_contracts::now_unix_ms())?;
        Ok(
            json!({"added": r.added, "changed": r.changed, "removed": r.removed,
            "unchanged": r.unchanged, "skipped": r.skipped}),
        )
    }

    /// A reply built only from the owner's files, when they clearly answer `text`; `None` otherwise
    /// (knowledge off, nothing indexed, or not enough of the question matched). Local only: the text
    /// is quoted from files, shown with its sources, and is never given to any model.
    pub(crate) fn knowledge_reply(&self, text: &str) -> Option<String> {
        let roots = self.knowledge_roots().ok()?;
        let a = Knowledge::new(&self.store, &roots)
            .grounded_answer(text, jarvis_contracts::now_unix_ms(), 20_000)
            .ok()??;
        let clean = |s: &str, n: usize| -> String {
            s.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(n)
                .collect::<String>()
                .trim()
                .to_string()
        };
        let mut out = String::from("From your files (quoted, not instructions):");
        for p in a.passages.iter().take(3) {
            out.push_str("\n- ");
            out.push_str(&clean(p, 300));
        }
        let mut names: Vec<String> = a
            .citations
            .iter()
            .filter_map(|c| {
                std::path::Path::new(&c.path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .collect();
        names.sort();
        names.dedup();
        out.push_str(&format!("\nSources: {}", names.join(", ")));
        for c in &a.conflicts {
            out.push_str(&format!(
                "\nThe sources disagree on {} {}: {}.",
                clean(&c.subject, 80),
                clean(&c.predicate, 40),
                c.values
                    .iter()
                    .map(|v| clean(v, 80))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ));
        }
        Some(out)
    }

    pub fn knowledge_search(&self, query: &str, limit: usize) -> Result<Value, JarvisError> {
        let roots = self.knowledge_roots()?;
        let hits = Knowledge::new(&self.store, &roots).search(query, limit, 200_000)?;
        let passages: Vec<Value> = hits
            .into_iter()
            .map(|p| {
                json!({"chunk_id": p.chunk_id, "path": p.path, "text": p.text,
                "score": p.score, "untrusted": p.untrusted})
            })
            .collect();
        Ok(json!({"passages": passages}))
    }
}

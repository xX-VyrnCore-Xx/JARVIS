//! Changing files for the owner (ADR-035). A request checks everything it can, stages the new content
//! under its SHA-256 and puts the exact change in front of the owner as an approval. Only the owner's
//! grant makes it happen, once: the core checks the staged content against the hash that was shown and
//! resolves the paths again, so what runs is what was shown. Every outcome is audited (paths, never
//! content). Replaced content is kept in `<data>/trash` for 30 days.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_security::approval::Pending;
use jarvis_tools::files as fs;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

pub(crate) const PREFIX: &str = "core.fs.";
const MAX_TARGET: usize = 1000;
const STAGING_KEEP_MS: i64 = 2 * crate::approvals::TTL_MS;

fn invalid(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The end of a path, for a summary that must stay short.
fn tail(p: &str) -> String {
    let n = p.chars().count();
    if n <= 110 {
        p.to_string()
    } else {
        format!("…{}", p.chars().skip(n - 109).collect::<String>())
    }
}

impl Core {
    fn staging_dir(&self) -> PathBuf {
        self.data_dir.join("staging")
    }

    fn trash_dir(&self) -> PathBuf {
        self.data_dir.join("trash")
    }

    /// Ask for a change: `create`, `write`, `move`, `mkdir` or `delete` (to the Recycle Bin). Returns the approval to decide.
    pub fn file_request(&self, a: &Value) -> Result<Value, JarvisError> {
        self.admit()?;
        let t = self.tools()?;
        let op = a["op"].as_str().ok_or_else(|| invalid("no operation"))?;
        let path = a["path"].as_str().ok_or_else(|| invalid("no path"))?;
        let bad = |e: &str| JarvisError::new(ErrorCode::PermissionDenied, e);
        let mut target = json!({"op": op});
        let summary;
        match op {
            "create" | "write" => {
                let content = a["content"].as_str().ok_or_else(|| invalid("no content"))?;
                if content.len() > fs::MAX_WRITE {
                    return Err(invalid("too large to write in one go"));
                }
                let real = if op == "create" {
                    fs::check_create(&t.roots, path)
                } else {
                    fs::check_write(&t.roots, path)
                }
                .map_err(bad)?;
                let sha = hex(&Sha256::digest(content.as_bytes()));
                let shown = tail(&real.display().to_string());
                summary = if op == "create" {
                    format!(
                        "Create the file \"{shown}\" ({} bytes, SHA-256 {}). Nothing is replaced.",
                        content.len(),
                        &sha[..12]
                    )
                } else {
                    format!("Replace the content of \"{shown}\" with {} bytes (SHA-256 {}). The old version is kept 30 days.", content.len(), &sha[..12])
                };
                target["path"] = json!(real.display().to_string());
                target["sha256"] = json!(sha);
                target["bytes"] = json!(content.len());
                self.stage(&sha, content.as_bytes())?;
            }
            "mkdir" => {
                let real = fs::check_create(&t.roots, path).map_err(bad)?;
                summary = format!(
                    "Create the folder \"{}\".",
                    tail(&real.display().to_string())
                );
                target["path"] = json!(real.display().to_string());
            }
            "delete" => {
                let (real, size) = fs::check_delete(&t.roots, path).map_err(bad)?;
                summary = format!(
                    "Move \"{}\" to the Recycle Bin ({} item(s), {} bytes). If the Recycle Bin is turned off for that drive, Windows deletes it for good.",
                    tail(&real.display().to_string()),
                    size.items,
                    size.bytes
                );
                target["path"] = json!(real.display().to_string());
            }
            "move" => {
                let to = a["to"].as_str().ok_or_else(|| invalid("no destination"))?;
                let (src, dst) = fs::check_move(&t.roots, path, to).map_err(bad)?;
                summary = format!(
                    "Move \"{}\" to \"{}\". Nothing is replaced.",
                    tail(&src.display().to_string()),
                    tail(&dst.display().to_string())
                );
                target["path"] = json!(src.display().to_string());
                target["to"] = json!(dst.display().to_string());
            }
            _ => {
                return Err(invalid(
                    "an operation is create, write, move, mkdir or delete",
                ))
            }
        }
        let text = target.to_string();
        let refuse_and_clean = |e: JarvisError| {
            if let Some(sha) = target["sha256"].as_str() {
                let _ = std::fs::remove_file(self.staging_dir().join(sha));
            }
            e
        };
        if text.len() > MAX_TARGET {
            return Err(refuse_and_clean(invalid(
                "the path is too long to be shown for approval",
            )));
        }
        let tool = format!("{PREFIX}{op}");
        let id = self
            .ask_core(&tool, &text, &summary)
            .map_err(refuse_and_clean)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    fn stage(&self, sha: &str, bytes: &[u8]) -> Result<(), JarvisError> {
        let dir = self.staging_dir();
        std::fs::create_dir_all(&dir).map_err(|_| invalid("cannot prepare the change"))?;
        // Old staged copies belong to approvals that expired or were never decided.
        let now = std::time::SystemTime::now();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let old = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .is_some_and(|d| d.as_millis() as i64 > STAGING_KEEP_MS);
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
        std::fs::write(dir.join(sha), bytes).map_err(|_| invalid("cannot prepare the change"))
    }

    /// The owner said no (or the approval is spent): the staged copy is not needed any more.
    pub(crate) fn fs_cleanup(&self, p: &Pending) {
        if let Some(sha) = serde_json::from_str::<Value>(&p.target)
            .ok()
            .and_then(|t| t["sha256"].as_str().map(str::to_string))
        {
            if sha.chars().all(|c| c.is_ascii_hexdigit()) {
                let _ = std::fs::remove_file(self.staging_dir().join(sha));
            }
        }
    }

    /// Run an approved change. Called by the approval flow after the grant is consumed.
    pub(crate) fn run_fs(&self, p: &Pending, t: &Value) -> Result<(), JarvisError> {
        let tools = self.tools()?;
        let op = p.tool.strip_prefix(PREFIX).unwrap_or("");
        let path = t["path"].as_str().unwrap_or("");
        let audit_name = format!("fs.{op}");
        let result = self.run_fs_inner(&tools.roots, op, t);
        match &result {
            Ok(()) => self.audit_tool(&audit_name, path, "allowed", "OK"),
            Err(e) => self.audit_tool(&audit_name, path, "failed", e.code.as_str()),
        }
        self.fs_cleanup(p);
        result
    }

    fn run_fs_inner(&self, roots: &[PathBuf], op: &str, t: &Value) -> Result<(), JarvisError> {
        let deny = |e: &str| JarvisError::new(ErrorCode::PermissionDenied, e);
        let path = t["path"].as_str().ok_or_else(|| invalid("no path"))?;
        let now = jarvis_contracts::now_unix_ms();
        match op {
            "create" | "write" => {
                let sha = t["sha256"]
                    .as_str()
                    .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
                    .ok_or_else(|| invalid("no content hash"))?;
                let bytes = std::fs::read(self.staging_dir().join(sha))
                    .map_err(|_| invalid("the staged content is gone"))?;
                if hex(&Sha256::digest(&bytes)) != sha {
                    return Err(deny("the content changed since it was shown"));
                }
                if op == "create" {
                    fs::create_file(roots, path, &bytes)
                        .map(|_| ())
                        .map_err(deny)
                } else {
                    let trash = self.trash_dir();
                    fs::write_replace(roots, path, &bytes, &trash, now).map_err(deny)?;
                    fs::prune_backups(&trash, now);
                    Ok(())
                }
            }
            "mkdir" => fs::create_folder(roots, path).map(|_| ()).map_err(deny),
            "delete" => fs::delete_to_recycle(roots, path).map(|_| ()).map_err(deny),
            "move" => {
                let to = t["to"].as_str().ok_or_else(|| invalid("no destination"))?;
                fs::move_path(roots, path, to).map(|_| ()).map_err(deny)
            }
            _ => Err(invalid("unknown action")),
        }
    }
}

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

    /// Ask to allow a folder for the files tool. Whole drives, the user's home itself, system folders and
    /// the core's own data can never be allowed. The owner must approve; nothing changes before.
    pub fn folder_request(&self, path: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        let real = self.checked_folder(path)?;
        let shown = tail(&real.display().to_string());
        let summary = format!(
            "Allow JARVIS to read and search files inside \"{shown}\". Creating, replacing, moving and deleting there still ask you every time; passwords, keys and similar files stay locked."
        );
        let target = json!({"op": "root", "path": real.display().to_string()}).to_string();
        if target.len() > MAX_TARGET {
            return Err(invalid("the path is too long to be shown for approval"));
        }
        let id = self.ask_core(&format!("{PREFIX}root"), &target, &summary)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    fn checked_folder(&self, path: &str) -> Result<PathBuf, JarvisError> {
        let deny = |m: &str| JarvisError::new(ErrorCode::PermissionDenied, m);
        let p = std::path::Path::new(path);
        if !p.is_absolute()
            || path.chars().any(char::is_control)
            || path.split(['/', '\\']).any(|c| c == "..")
        {
            return Err(invalid("a folder is an absolute path without .."));
        }
        let real = std::fs::canonicalize(p)
            .ok()
            .filter(|c| c.is_dir())
            .ok_or_else(|| invalid("that folder does not exist"))?;
        if real.parent().is_none() || (cfg!(windows) && real.components().count() <= 2) {
            return Err(deny("a whole drive cannot be allowed: choose a folder"));
        }
        let data = std::fs::canonicalize(&self.data_dir).unwrap_or_else(|_| self.data_dir.clone());
        if real.starts_with(&data) || data.starts_with(&real) {
            return Err(deny(
                "JARVIS's own data folder, or one that contains it, cannot be allowed",
            ));
        }
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        if home
            .and_then(|h| std::fs::canonicalize(h).ok())
            .is_some_and(|h| h == real)
        {
            return Err(deny(
                "choose a folder inside your home folder, such as Documents",
            ));
        }
        for var in [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
        ] {
            let sys = std::env::var_os(var).and_then(|v| std::fs::canonicalize(v).ok());
            if sys.is_some_and(|s| real.starts_with(&s)) {
                return Err(deny("a system folder cannot be allowed"));
            }
        }
        Ok(real)
    }

    /// Whether results from `path` may be sent to the cloud model: it must lie inside a folder the owner
    /// switched on (ADR-037). Off by default; an unreadable or relative path is never allowed.
    pub fn cloud_ok(&self, path: &str) -> bool {
        if path.split(['/', '\\']).any(|c| c == "..") {
            return false;
        }
        // A path that does not exist yet (a file about to be created) is judged by its folder.
        let p = std::path::Path::new(path);
        let real = std::fs::canonicalize(p).or_else(|_| {
            let name = p.file_name().ok_or(std::io::ErrorKind::NotFound)?;
            std::fs::canonicalize(p.parent().ok_or(std::io::ErrorKind::NotFound)?)
                .map(|d| d.join(name))
        });
        let Ok(real) = real else {
            return false;
        };
        self.cloud_folders()
            .unwrap_or_default()
            .iter()
            .any(|f| real.starts_with(f))
    }

    pub(crate) fn cloud_folders(&self) -> Result<Vec<String>, JarvisError> {
        self.store.read(|c| {
            let mut st = c.prepare("SELECT path FROM folder_cloud ORDER BY path")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            rows.collect::<Result<Vec<_>, _>>()
        })
    }

    /// Switch "results may be sent to the cloud model" for an allowed folder. Turning it on shows the
    /// owner exactly which folder and waits for the approval; turning it off needs none.
    pub fn folder_cloud(&self, path: &str, on: bool) -> Result<Value, JarvisError> {
        self.admit()?;
        let t = self.tools()?;
        let real = std::fs::canonicalize(path)
            .ok()
            .filter(|c| t.roots.contains(c))
            .ok_or_else(|| invalid("that is not one of the allowed folders"))?;
        let shown = real.display().to_string();
        if !on {
            self.store
                .write(|tx| tx.execute("DELETE FROM folder_cloud WHERE path = ?1", [&shown]))?;
            self.audit_tool("fs.cloud", &shown, "allowed", "OFF");
            return Ok(json!({"cloud": false}));
        }
        let summary = format!(
            "Allow what JARVIS reads in \"{}\" (file text, command output) to be sent to the cloud model while an agent works for you. Passwords, keys and locked files are never sent. You can switch this off at any time.",
            tail(&shown)
        );
        let target = json!({"op": "cloud", "path": shown}).to_string();
        if target.len() > MAX_TARGET {
            return Err(invalid("the path is too long to be shown for approval"));
        }
        let id = self.ask_core(&format!("{PREFIX}cloud"), &target, &summary)?;
        Ok(json!({"approval": id, "summary": summary}))
    }

    fn allow_cloud(&self, t: &Value) -> Result<(), JarvisError> {
        let tools = self.tools()?;
        // Checked again now, exactly as when it was asked.
        let real = std::fs::canonicalize(t["path"].as_str().ok_or_else(|| invalid("no path"))?)
            .ok()
            .filter(|c| tools.roots.contains(c))
            .ok_or_else(|| invalid("that is not one of the allowed folders"))?;
        let now = jarvis_contracts::now_unix_ms();
        self.store.write(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO folder_cloud(path, allowed_at) VALUES (?1, ?2)",
                jarvis_store::rusqlite::params![real.display().to_string(), now],
            )
        })?;
        self.audit_tool("fs.cloud", &real.display().to_string(), "allowed", "ON");
        Ok(())
    }

    /// Take a folder away. It only reduces access, so it needs no approval. A folder that comes from the
    /// configuration is removed there, not here.
    pub fn folder_remove(&self, path: &str) -> Result<Value, JarvisError> {
        let removed = self
            .store
            .write(|tx| tx.execute("DELETE FROM tool_roots WHERE path = ?1", [path]))?;
        if removed > 0 {
            self.store
                .write(|tx| tx.execute("DELETE FROM folder_cloud WHERE path = ?1", [path]))?;
        }
        if removed == 0 {
            return Err(invalid("that folder was not added here; folders of the configuration are changed in the configuration"));
        }
        self.reload_tools()?;
        self.tools_status()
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
        if p.tool == format!("{PREFIX}root") {
            return self.add_folder(t);
        }
        if p.tool == format!("{PREFIX}cloud") {
            return self.allow_cloud(t);
        }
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

    fn add_folder(&self, t: &Value) -> Result<(), JarvisError> {
        // Checked again now, exactly as when it was asked.
        let real = self.checked_folder(t["path"].as_str().ok_or_else(|| invalid("no path"))?)?;
        let now = jarvis_contracts::now_unix_ms();
        self.store.write(|tx| {
            tx.execute(
                "INSERT OR IGNORE INTO tool_roots(path, added_at) VALUES (?1, ?2)",
                jarvis_store::rusqlite::params![real.display().to_string(), now],
            )
        })?;
        self.audit_tool("fs.folder", &real.display().to_string(), "allowed", "OK");
        self.reload_tools()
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

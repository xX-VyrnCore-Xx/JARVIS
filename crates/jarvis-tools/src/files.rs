//! The read side of the files tool (ADR-035): `fs.read` and `fs.search`, and the list of files that
//! stay locked even inside a folder the owner allowed. Everything here is read-only and bounded.

use crate::registry::Executor;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

/// The most `fs.read` returns in one call.
pub const MAX_READ: u64 = 262_144;
const MAX_MATCHES: usize = 200;
const MAX_DEPTH: usize = 8;
const MAX_FILES: usize = 5_000;
const MAX_TEXT_FILE: u64 = 1 << 20;
const SNIPPET: usize = 160;
const SEARCH_BUDGET: Duration = Duration::from_secs(4);

const SECRET_SUFFIXES: [&str; 9] = [
    ".pem",
    ".key",
    ".pfx",
    ".p12",
    ".kdbx",
    ".token",
    ".ppk",
    ".keystore",
    ".jks",
];
const SECRET_PREFIXES: [&str; 8] = [
    ".env",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
    "credentials",
    ".netrc",
    ".npmrc",
];
const SECRET_FOLDERS: [&str; 5] = [".ssh", ".aws", ".gnupg", ".azure", "user data"];

/// A file or folder name that is never read, whatever folder it is in.
pub fn is_locked_name(name: &str) -> bool {
    let n = name.to_lowercase();
    SECRET_PREFIXES.iter().any(|p| n.starts_with(p))
        || SECRET_SUFFIXES.iter().any(|s| n.ends_with(s))
        || SECRET_FOLDERS.contains(&n.as_str())
        || n == ".pypirc"
}

/// Whether any part of `path` is locked, including `.git/config`.
pub fn is_locked(path: &Path) -> bool {
    let names: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    names.iter().any(|n| is_locked_name(n))
        || names.windows(2).any(|w| w[0] == ".git" && w[1] == "config")
}

fn text_of(bytes: &[u8]) -> Result<&str, String> {
    match std::str::from_utf8(bytes) {
        Ok(t) if !t.contains('\0') => Ok(t),
        Err(e) if e.error_len().is_none() => {
            // The cut fell inside a character at the very end: drop the incomplete part.
            let t = std::str::from_utf8(&bytes[..e.valid_up_to()]).map_err(|e| e.to_string())?;
            if t.contains('\0') {
                Err("binary".into())
            } else {
                Ok(t)
            }
        }
        _ => Err("binary".into()),
    }
}

pub struct FsRead;

impl Executor for FsRead {
    fn run(&self, input: &Value, paths: &HashMap<String, PathBuf>) -> Result<Value, String> {
        let path = paths.get("path").ok_or("no path")?;
        let offset = input.get("offset").and_then(Value::as_u64).unwrap_or(0);
        let length = input
            .get("length")
            .and_then(Value::as_u64)
            .unwrap_or(MAX_READ)
            .min(MAX_READ);
        let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let meta = f.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() {
            return Err("not a file".into());
        }
        f.seek(SeekFrom::Start(offset)).map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        f.take(length)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        let text = text_of(&buf)?;
        let end = offset + text.len() as u64;
        Ok(json!({"text": text, "offset": offset, "size": meta.len(), "eof": end >= meta.len()}))
    }
}

pub struct FsSearch;

impl Executor for FsSearch {
    fn run(&self, input: &Value, paths: &HashMap<String, PathBuf>) -> Result<Value, String> {
        let root = paths.get("path").ok_or("no path")?;
        if !root.is_dir() {
            return Err("not a folder".into());
        }
        let by_text = input["mode"] == "text";
        let query = input["query"].as_str().ok_or("no query")?.to_lowercase();
        let started = Instant::now();
        let (mut matches, mut truncated, mut scanned) = (Vec::<Value>::new(), false, 0usize);
        let mut stack = vec![(root.clone(), 0usize)];
        'walk: while let Some((dir, depth)) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            let mut entries: Vec<_> = rd.filter_map(Result::ok).collect();
            entries.sort_by_key(std::fs::DirEntry::file_name);
            // The stack is last in, first out: push folders in reverse so they are visited in order.
            let mut folders = Vec::new();
            for e in entries {
                let name = e.file_name().to_string_lossy().into_owned();
                let Ok(kind) = e.file_type() else { continue };
                if kind.is_symlink() || is_locked_name(&name) {
                    continue;
                }
                let rel = e
                    .path()
                    .strip_prefix(root)
                    .map(|r| {
                        r.components()
                            .map(|c| c.as_os_str().to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join("/")
                    })
                    .unwrap_or_default();
                if kind.is_dir() {
                    if depth < MAX_DEPTH {
                        folders.push((e.path(), depth + 1));
                    }
                    continue;
                }
                scanned += 1;
                if scanned > MAX_FILES || started.elapsed() > SEARCH_BUDGET {
                    truncated = true;
                    break 'walk;
                }
                if !by_text {
                    if name.to_lowercase().contains(&query) {
                        if matches.len() == MAX_MATCHES {
                            truncated = true;
                            break 'walk;
                        }
                        matches.push(json!({"path": rel, "line": 0, "snippet": ""}));
                    }
                    continue;
                }
                let Ok(meta) = e.metadata() else { continue };
                if meta.len() > MAX_TEXT_FILE {
                    continue;
                }
                let Ok(bytes) = std::fs::read(e.path()) else {
                    continue;
                };
                let Ok(text) = std::str::from_utf8(&bytes) else {
                    continue;
                };
                if text.contains('\0') {
                    continue;
                }
                for (i, line) in text.lines().enumerate() {
                    if line.to_lowercase().contains(&query) {
                        if matches.len() == MAX_MATCHES {
                            truncated = true;
                            break 'walk;
                        }
                        let snippet: String = line.trim().chars().take(SNIPPET).collect();
                        matches.push(json!({"path": rel, "line": i + 1, "snippet": snippet}));
                    }
                }
            }
            stack.extend(folders.into_iter().rev());
        }
        Ok(json!({"matches": matches, "truncated": truncated}))
    }
}

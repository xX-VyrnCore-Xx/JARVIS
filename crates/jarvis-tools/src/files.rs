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

// ---- Write side (ADR-035). Whether the owner approved is decided by the core before it calls these.

/// The most one create or replace writes.
pub const MAX_WRITE: usize = 1 << 20;
/// Replaced content is kept this long.
pub const BACKUP_KEEP_MS: i64 = 30 * 86_400_000;

fn reserved_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").to_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0")
        })
}

/// A name that is safe to create on every platform and is not locked.
pub fn valid_new_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.chars().count() > 255 || name == "." || name == ".." {
        return Err("a name is 1 to 255 characters");
    }
    if name
        .chars()
        .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    {
        return Err("the name has a character that is not allowed");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("a name cannot end with a dot or a space");
    }
    if reserved_device(name) {
        return Err("that name is reserved by Windows");
    }
    if is_locked_name(name) {
        return Err("that name is locked");
    }
    Ok(())
}

fn path_of(raw: &str) -> Result<PathBuf, &'static str> {
    let n = jarvis_security::policy::normalize(raw).ok_or("the path is not allowed")?;
    Ok(jarvis_security::policy::os_path(&n))
}

/// The part of `real` inside one of the roots, or an error when it lies outside all of them or is locked.
fn inside<'a>(roots: &[PathBuf], real: &'a Path) -> Result<&'a Path, &'static str> {
    let rel = roots
        .iter()
        .find_map(|r| real.strip_prefix(r).ok())
        .ok_or("the path is outside the allowed folders")?;
    if is_locked(rel) {
        return Err("the path is locked");
    }
    Ok(rel)
}

/// An existing file or folder, resolved through every link, inside the allowed folders.
fn resolve_existing(roots: &[PathBuf], raw: &str) -> Result<PathBuf, &'static str> {
    let real = std::fs::canonicalize(path_of(raw)?).map_err(|_| "the path does not exist")?;
    if inside(roots, &real)?.as_os_str().is_empty() {
        return Err("an allowed folder itself cannot be changed");
    }
    Ok(real)
}

/// A path that may not exist yet: its folder must exist inside the allowed folders and its name be valid.
fn resolve_new(roots: &[PathBuf], raw: &str) -> Result<PathBuf, &'static str> {
    let os = path_of(raw)?;
    let name = os
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the path has no usable name")?
        .to_string();
    valid_new_name(&name)?;
    let parent = std::fs::canonicalize(os.parent().ok_or("the path has no folder")?)
        .map_err(|_| "the folder does not exist")?;
    inside(roots, &parent)?;
    Ok(parent.join(name))
}

fn io(_: std::io::Error) -> &'static str {
    "the file operation failed"
}

pub fn create_file(roots: &[PathBuf], raw: &str, bytes: &[u8]) -> Result<PathBuf, &'static str> {
    use std::io::Write;
    if bytes.len() > MAX_WRITE {
        return Err("too large to write in one go");
    }
    let target = resolve_new(roots, raw)?;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map_err(io)?;
    f.write_all(bytes).map_err(io)?;
    f.sync_all().map_err(io)?;
    Ok(target)
}

pub fn create_folder(roots: &[PathBuf], raw: &str) -> Result<PathBuf, &'static str> {
    let target = resolve_new(roots, raw)?;
    std::fs::create_dir(&target).map_err(io)?;
    Ok(target)
}

static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Replace the content of an existing file. The old content is copied to `backups` first; the new
/// content is written to a temporary file next to it and renamed over it, so the file is never half-written.
pub fn write_replace(
    roots: &[PathBuf],
    raw: &str,
    bytes: &[u8],
    backups: &Path,
    now_ms: i64,
) -> Result<PathBuf, &'static str> {
    use std::io::Write;
    if bytes.len() > MAX_WRITE {
        return Err("too large to write in one go");
    }
    let target = resolve_existing(roots, raw)?;
    if !std::fs::metadata(&target).map_err(io)?.is_file() {
        return Err("only a file can be replaced");
    }
    let seq = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("the path has no usable name")?;
    std::fs::create_dir_all(backups).map_err(io)?;
    std::fs::copy(&target, backups.join(format!("{now_ms}-{seq}-{name}"))).map_err(io)?;
    let temp = target.with_file_name(format!(".jarvis-tmp-{now_ms}-{seq}"));
    let written = std::fs::File::create(&temp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if written.is_err() || std::fs::rename(&temp, &target).is_err() {
        let _ = std::fs::remove_file(&temp);
        return Err("the file operation failed");
    }
    Ok(target)
}

/// Delete the backups older than 30 days; a name that does not start with a time is left alone.
pub fn prune_backups(backups: &Path, now_ms: i64) -> usize {
    let Ok(rd) = std::fs::read_dir(backups) else {
        return 0;
    };
    rd.filter_map(Result::ok)
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .split('-')
                .next()
                .and_then(|t| t.parse::<i64>().ok())
                .is_some_and(|t| now_ms - t > BACKUP_KEEP_MS)
        })
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

/// Move or rename inside the allowed folders. Never replaces anything.
pub fn move_path(roots: &[PathBuf], from: &str, to: &str) -> Result<PathBuf, &'static str> {
    let src = resolve_existing(roots, from)?;
    let dst = resolve_new(roots, to)?;
    if std::fs::symlink_metadata(&dst).is_ok() {
        return Err("the destination already exists");
    }
    if dst.starts_with(&src) {
        return Err("a folder cannot be moved into itself");
    }
    std::fs::rename(&src, &dst).map_err(io)?;
    Ok(dst)
}

// ---- Checks made when a change is asked for, before the owner is asked. They change nothing.

/// Where a new file would go; refuses when the name is taken.
pub fn check_create(roots: &[PathBuf], raw: &str) -> Result<PathBuf, &'static str> {
    let target = resolve_new(roots, raw)?;
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err("that name already exists");
    }
    Ok(target)
}

/// The existing file a replace would touch.
pub fn check_write(roots: &[PathBuf], raw: &str) -> Result<PathBuf, &'static str> {
    let target = resolve_existing(roots, raw)?;
    if !std::fs::metadata(&target).map_err(io)?.is_file() {
        return Err("only a file can be replaced");
    }
    Ok(target)
}

/// What a move would do: the real source and the destination, which must not exist.
pub fn check_move(
    roots: &[PathBuf],
    from: &str,
    to: &str,
) -> Result<(PathBuf, PathBuf), &'static str> {
    let src = resolve_existing(roots, from)?;
    let dst = check_create(roots, to)?;
    if dst.starts_with(&src) {
        return Err("a folder cannot be moved into itself");
    }
    Ok((src, dst))
}

// ---- Delete: only to the Windows Recycle Bin, never for good.

/// The most the Recycle Bin is trusted with in one go; bigger and Windows may delete for good.
pub const MAX_DELETE_ITEMS: u64 = 1_000;
pub const MAX_DELETE_BYTES: u64 = 200 << 20;

/// How much a delete would take: files and folders counted, and bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub items: u64,
    pub bytes: u64,
}

fn measure(path: &Path, size: &mut Size) -> Result<(), &'static str> {
    let meta = std::fs::symlink_metadata(path).map_err(io)?;
    size.items += 1;
    if meta.is_file() {
        size.bytes += meta.len();
    }
    if size.items > MAX_DELETE_ITEMS || size.bytes > MAX_DELETE_BYTES {
        return Err("too big for the Recycle Bin: do it yourself in File Explorer");
    }
    // A link inside is counted as one item and never followed.
    if meta.is_dir() {
        for e in std::fs::read_dir(path).map_err(io)?.filter_map(Result::ok) {
            measure(&e.path(), size)?;
        }
    }
    Ok(())
}

/// The real path a delete would take to the Recycle Bin, and how big it is.
pub fn check_delete(roots: &[PathBuf], raw: &str) -> Result<(PathBuf, Size), &'static str> {
    let target = resolve_existing(roots, raw)?;
    let mut size = Size { items: 0, bytes: 0 };
    measure(&target, &mut size)?;
    Ok((target, size))
}

#[cfg(windows)]
fn recycle(path: &Path) -> Result<(), &'static str> {
    jarvis_winpipe::shell::recycle(path).map_err(|_| "the Recycle Bin did not take it")
}

#[cfg(not(windows))]
fn recycle(_path: &Path) -> Result<(), &'static str> {
    Err("there is no Recycle Bin on this platform")
}

/// Move to the Recycle Bin (Windows only); the path is checked again first.
pub fn delete_to_recycle(roots: &[PathBuf], raw: &str) -> Result<PathBuf, &'static str> {
    let (target, _) = check_delete(roots, raw)?;
    recycle(&target)?;
    Ok(target)
}

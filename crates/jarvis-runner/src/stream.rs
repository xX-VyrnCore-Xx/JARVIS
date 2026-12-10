//! The file stream between the core and the runner: bounded, path-checked, links refused.

use std::fs;
use std::io::{self, Read, Write};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    /// Only in what the runner sends back: this path was removed.
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Relative, `/` separated, no `.` or `..`, no empty parts.
    pub path: String,
    pub kind: Kind,
    pub mode: u32,
    pub data: Vec<u8>,
}

/// Bounds for one stream. The reader refuses anything larger; the packer stops at the same numbers.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_entries: usize,
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_entries: 2_000,
            max_file_bytes: 8 * 1024 * 1024,
            max_total_bytes: 32 * 1024 * 1024,
            max_depth: 12,
        }
    }
}

#[derive(Debug)]
pub enum StreamError {
    Io(io::Error),
    Bad(&'static str),
    TooBig(&'static str),
}

impl std::fmt::Display for StreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StreamError::Io(e) => write!(f, "{e}"),
            StreamError::Bad(m) | StreamError::TooBig(m) => f.write_str(m),
        }
    }
}

impl From<io::Error> for StreamError {
    fn from(e: io::Error) -> Self {
        StreamError::Io(e)
    }
}

const MAX_PATH: usize = 400;

/// A path that may be written below a folder: relative, plain names only.
pub fn valid_rel_path(p: &str, max_depth: usize) -> bool {
    if p.is_empty()
        || p.len() > MAX_PATH
        || p.starts_with('/')
        || p.contains('\0')
        || p.contains('\\')
    {
        return false;
    }
    let parts: Vec<&str> = p.split('/').collect();
    parts.len() <= max_depth
        && parts
            .iter()
            .all(|c| !c.is_empty() && *c != "." && *c != "..")
}

fn kind_byte(k: Kind) -> u8 {
    match k {
        Kind::File => 1,
        Kind::Dir => 2,
        Kind::Delete => 3,
    }
}

/// One entry: kind, path length (u16), path, mode (u32), data length (u64), data. All big endian.
pub fn write_entry(w: &mut impl Write, e: &Entry) -> io::Result<()> {
    w.write_all(&[kind_byte(e.kind)])?;
    w.write_all(&(e.path.len() as u16).to_be_bytes())?;
    w.write_all(e.path.as_bytes())?;
    w.write_all(&e.mode.to_be_bytes())?;
    w.write_all(&(e.data.len() as u64).to_be_bytes())?;
    w.write_all(&e.data)
}

/// The end of a stream.
pub fn write_end(w: &mut impl Write) -> io::Result<()> {
    w.write_all(&[0])
}

fn read_exact_n(r: &mut impl Read, n: usize) -> Result<Vec<u8>, StreamError> {
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

/// Read entries until the end marker, refusing bad paths, duplicates and anything over the limits.
pub fn read_entries(r: &mut impl Read, lim: &Limits) -> Result<Vec<Entry>, StreamError> {
    let mut out: Vec<Entry> = Vec::new();
    let mut total: u64 = 0;
    let mut seen = std::collections::HashSet::new();
    loop {
        let mut k = [0u8; 1];
        r.read_exact(&mut k)?;
        let kind = match k[0] {
            0 => return Ok(out),
            1 => Kind::File,
            2 => Kind::Dir,
            3 => Kind::Delete,
            _ => return Err(StreamError::Bad("unknown entry kind")),
        };
        if out.len() >= lim.max_entries {
            return Err(StreamError::TooBig("too many files"));
        }
        let plen = u16::from_be_bytes(read_exact_n(r, 2)?.try_into().unwrap_or([0; 2])) as usize;
        if plen > MAX_PATH {
            return Err(StreamError::Bad("path too long"));
        }
        let path = String::from_utf8(read_exact_n(r, plen)?)
            .map_err(|_| StreamError::Bad("path is not text"))?;
        if !valid_rel_path(&path, lim.max_depth) {
            return Err(StreamError::Bad("path is not allowed"));
        }
        let mode = u32::from_be_bytes(read_exact_n(r, 4)?.try_into().unwrap_or([0; 4]));
        let dlen = u64::from_be_bytes(read_exact_n(r, 8)?.try_into().unwrap_or([0; 8]));
        if dlen > lim.max_file_bytes {
            return Err(StreamError::TooBig("a file is too big"));
        }
        if kind != Kind::File && dlen != 0 {
            return Err(StreamError::Bad("only files carry data"));
        }
        total += dlen;
        if total > lim.max_total_bytes {
            return Err(StreamError::TooBig("the folder is too big"));
        }
        if !seen.insert(path.clone()) {
            return Err(StreamError::Bad("a path appears twice"));
        }
        let data = read_exact_n(r, dlen as usize)?;
        out.push(Entry {
            path,
            kind,
            mode: mode & 0o777,
            data,
        });
    }
}

/// Read a folder into entries. A link or any other special file makes it refuse: nothing is followed.
pub fn pack_dir(root: &Path, lim: &Limits) -> Result<Vec<Entry>, StreamError> {
    let mut out = Vec::new();
    let mut total = 0u64;
    walk(root, "", lim, &mut total, &mut out)?;
    Ok(out)
}

fn walk(
    dir: &Path,
    prefix: &str,
    lim: &Limits,
    total: &mut u64,
    out: &mut Vec<Entry>,
) -> Result<(), StreamError> {
    let mut names: Vec<_> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    names.sort_by_key(|e| e.file_name());
    for e in names {
        let name = e.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        if !valid_rel_path(&rel, lim.max_depth) {
            return Err(StreamError::Bad("a name or depth is not allowed"));
        }
        let ft = e.file_type()?;
        if out.len() >= lim.max_entries {
            return Err(StreamError::TooBig("too many files"));
        }
        let meta = fs::symlink_metadata(e.path())?;
        let mode = mode_of(&meta);
        if ft.is_symlink() {
            return Err(StreamError::Bad("the folder holds a link"));
        } else if ft.is_dir() {
            out.push(Entry {
                path: rel.clone(),
                kind: Kind::Dir,
                mode,
                data: Vec::new(),
            });
            walk(&e.path(), &rel, lim, total, out)?;
        } else if ft.is_file() {
            if meta.len() > lim.max_file_bytes {
                return Err(StreamError::TooBig("a file is too big"));
            }
            *total += meta.len();
            if *total > lim.max_total_bytes {
                return Err(StreamError::TooBig("the folder is too big"));
            }
            out.push(Entry {
                path: rel,
                kind: Kind::File,
                mode,
                data: fs::read(e.path())?,
            });
        } else {
            return Err(StreamError::Bad("the folder holds a special file"));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn mode_of(m: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    m.permissions().mode() & 0o777
}
#[cfg(not(unix))]
fn mode_of(_: &fs::Metadata) -> u32 {
    0o644
}

/// Write entries below `dest` (which must exist and be empty or new). Paths are checked again; a file is
/// never written over an existing one and no link is ever created. Deletes are applied only to plain files.
pub fn unpack(dest: &Path, entries: &[Entry], lim: &Limits) -> Result<(), StreamError> {
    for e in entries {
        if !valid_rel_path(&e.path, lim.max_depth) {
            return Err(StreamError::Bad("path is not allowed"));
        }
        let target = dest.join(&e.path);
        match e.kind {
            Kind::Dir => {
                fs::create_dir_all(&target)?;
            }
            Kind::File => {
                if let Some(p) = target.parent() {
                    fs::create_dir_all(p)?;
                }
                let mut f = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                f.write_all(&e.data)?;
                set_mode(&target, e.mode)?;
            }
            Kind::Delete => return Err(StreamError::Bad("a delete cannot be unpacked")),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn set_mode(p: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(mode & 0o777))
}
#[cfg(not(unix))]
fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

/// What changed between the folder as sent and as it is now: new or different files and folders, and
/// removed files. Folders are never reported as deleted (only files are).
pub fn diff(before: &[Entry], after: &[Entry]) -> Vec<Entry> {
    use std::collections::HashMap;
    let old: HashMap<&str, &Entry> = before.iter().map(|e| (e.path.as_str(), e)).collect();
    let new: std::collections::HashSet<&str> = after.iter().map(|e| e.path.as_str()).collect();
    let mut out = Vec::new();
    for e in after {
        match old.get(e.path.as_str()) {
            Some(o) if o.kind == e.kind && o.data == e.data && o.mode == e.mode => {}
            _ => out.push(e.clone()),
        }
    }
    for e in before {
        if e.kind == Kind::File && !new.contains(e.path.as_str()) {
            out.push(Entry {
                path: e.path.clone(),
                kind: Kind::Delete,
                mode: 0,
                data: Vec::new(),
            });
        }
    }
    out
}

/// Put the runner's changes into the real folder (core side). Every path is checked again, no folder on
/// the way may be a link, a name the owner's rules call locked is never written, only plain files are
/// replaced or removed, and a file is replaced through a temporary name so a failure leaves the old one.
/// Returns how many entries were applied.
pub fn apply_changes(
    dest: &Path,
    changes: &[Entry],
    lim: &Limits,
    name_ok: &dyn Fn(&str) -> bool,
) -> Result<usize, StreamError> {
    // Validate everything first: nothing is changed unless every entry is acceptable.
    for e in changes {
        if !valid_rel_path(&e.path, lim.max_depth) {
            return Err(StreamError::Bad("a changed path is not allowed"));
        }
        if !e.path.split('/').all(name_ok) {
            return Err(StreamError::Bad("a changed name is locked"));
        }
        let mut cur = dest.to_path_buf();
        let parts: Vec<&str> = e.path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            cur.push(part);
            let last = i + 1 == parts.len();
            match fs::symlink_metadata(&cur) {
                Ok(m) if m.file_type().is_symlink() => {
                    return Err(StreamError::Bad("a link is in the way"));
                }
                Ok(m) if !last && !m.is_dir() => {
                    return Err(StreamError::Bad("a file is in the way of a folder"));
                }
                Ok(m) if last && e.kind == Kind::File && !m.is_file() => {
                    return Err(StreamError::Bad("a folder is in the way of a file"));
                }
                Ok(m) if last && e.kind == Kind::Delete && !m.is_file() => {
                    return Err(StreamError::Bad("only plain files are removed"));
                }
                _ => {}
            }
        }
    }
    let mut n = 0;
    for e in changes {
        let target = dest.join(&e.path);
        match e.kind {
            Kind::Dir => fs::create_dir_all(&target)?,
            Kind::File => {
                if let Some(p) = target.parent() {
                    fs::create_dir_all(p)?;
                }
                let tmp = target.with_extension(format!("jarvis-tmp-{}", std::process::id()));
                {
                    let mut f = fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&tmp)?;
                    f.write_all(&e.data)?;
                }
                set_mode(&tmp, e.mode & 0o755)?;
                fs::rename(&tmp, &target)?;
            }
            Kind::Delete => {
                if fs::symlink_metadata(&target).is_ok() {
                    fs::remove_file(&target)?;
                }
            }
        }
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("jarvis-runner-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn roundtrip(entries: &[Entry]) -> Result<Vec<Entry>, StreamError> {
        let mut buf = Vec::new();
        for e in entries {
            write_entry(&mut buf, e).unwrap();
        }
        write_end(&mut buf).unwrap();
        read_entries(&mut buf.as_slice(), &Limits::default())
    }

    fn file(p: &str, d: &[u8]) -> Entry {
        Entry {
            path: p.into(),
            kind: Kind::File,
            mode: 0o644,
            data: d.to_vec(),
        }
    }

    #[test]
    fn paths_that_escape_or_are_odd_are_refused() {
        for bad in [
            "",
            "/etc/passwd",
            "../x",
            "a/../b",
            "a//b",
            "./a",
            "a/.",
            "a\\b",
            "a\0b",
        ] {
            assert!(!valid_rel_path(bad, 12), "{bad:?}");
        }
        assert!(valid_rel_path("src/main.rs", 12));
        assert!(!valid_rel_path("a/".repeat(13).trim_end_matches('/'), 12));
    }

    #[test]
    fn a_stream_round_trips_and_a_bad_path_is_refused_on_read() {
        let es = vec![
            Entry {
                path: "d".into(),
                kind: Kind::Dir,
                mode: 0o755,
                data: vec![],
            },
            file("d/a.txt", b"hello"),
        ];
        assert_eq!(roundtrip(&es).unwrap(), es);
        assert!(matches!(
            roundtrip(&[file("../x", b"1")]),
            Err(StreamError::Bad(_))
        ));
        assert!(matches!(
            roundtrip(&[file("a", b"1"), file("a", b"2")]),
            Err(StreamError::Bad(_))
        ));
    }

    #[test]
    fn limits_hold_on_read() {
        let lim = Limits {
            max_entries: 2,
            max_file_bytes: 4,
            max_total_bytes: 6,
            max_depth: 4,
        };
        let enc = |es: &[Entry]| {
            let mut b = Vec::new();
            for e in es {
                write_entry(&mut b, e).unwrap();
            }
            write_end(&mut b).unwrap();
            b
        };
        let r = |es: &[Entry]| read_entries(&mut enc(es).as_slice(), &lim);
        assert!(r(&[file("a", b"1"), file("b", b"1")]).is_ok());
        assert!(matches!(
            r(&[file("a", b"1"), file("b", b"1"), file("c", b"1")]),
            Err(StreamError::TooBig(_))
        ));
        assert!(matches!(
            r(&[file("a", b"12345")]),
            Err(StreamError::TooBig(_))
        ));
        assert!(matches!(
            r(&[file("a", b"1234"), file("b", b"123")]),
            Err(StreamError::TooBig(_))
        ));
        // A truncated stream is an error, not a short folder.
        let mut cut = enc(&[file("a", b"1234")]);
        cut.truncate(cut.len() - 3);
        assert!(matches!(
            read_entries(&mut cut.as_slice(), &lim),
            Err(StreamError::Io(_))
        ));
        // A dir with data and an unknown kind are refused.
        assert!(matches!(
            r(&[Entry {
                path: "d".into(),
                kind: Kind::Dir,
                mode: 0o755,
                data: b"x".to_vec()
            }]),
            Err(StreamError::Bad(_))
        ));
        assert!(matches!(
            read_entries(&mut [9u8].as_slice(), &lim),
            Err(StreamError::Bad(_))
        ));
    }

    #[test]
    fn pack_and_unpack_keep_the_tree_and_diff_finds_changes() {
        let src = tmp("pack-src");
        fs::create_dir_all(src.join("sub")).unwrap();
        fs::write(src.join("a.txt"), b"one").unwrap();
        fs::write(src.join("sub/b.txt"), b"two").unwrap();
        let es = pack_dir(&src, &Limits::default()).unwrap();
        assert_eq!(es.len(), 3);
        let dst = tmp("pack-dst");
        unpack(&dst, &es, &Limits::default()).unwrap();
        assert_eq!(fs::read(dst.join("sub/b.txt")).unwrap(), b"two");
        // The same tree again changes nothing; edits, additions and removals show up.
        assert!(diff(&es, &pack_dir(&dst, &Limits::default()).unwrap()).is_empty());
        fs::write(dst.join("a.txt"), b"ONE").unwrap();
        fs::write(dst.join("new.txt"), b"n").unwrap();
        fs::remove_file(dst.join("sub/b.txt")).unwrap();
        let d = diff(&es, &pack_dir(&dst, &Limits::default()).unwrap());
        let find = |p: &str| {
            d.iter()
                .find(|e| e.path == p)
                .map(|e| (e.kind, e.data.clone()))
        };
        assert_eq!(find("a.txt"), Some((Kind::File, b"ONE".to_vec())));
        assert_eq!(find("new.txt"), Some((Kind::File, b"n".to_vec())));
        assert_eq!(find("sub/b.txt"), Some((Kind::Delete, vec![])));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_folder_makes_packing_refuse() {
        let src = tmp("pack-link");
        fs::write(src.join("a.txt"), b"x").unwrap();
        std::os::unix::fs::symlink("/etc/hosts", src.join("l")).unwrap();
        assert!(matches!(
            pack_dir(&src, &Limits::default()),
            Err(StreamError::Bad(_))
        ));
    }

    #[test]
    fn unpack_never_overwrites_and_refuses_deletes_and_bad_paths() {
        let dst = tmp("unpack-guard");
        fs::write(dst.join("x"), b"mine").unwrap();
        let lim = Limits::default();
        assert!(unpack(&dst, &[file("x", b"other")], &lim).is_err());
        assert_eq!(fs::read(dst.join("x")).unwrap(), b"mine");
        assert!(unpack(&dst, &[file("../escape", b"1")], &lim).is_err());
        assert!(!dst.parent().unwrap().join("escape").exists());
        let del = Entry {
            path: "x".into(),
            kind: Kind::Delete,
            mode: 0,
            data: vec![],
        };
        assert!(unpack(&dst, &[del], &lim).is_err());
    }

    #[test]
    fn applying_changes_stays_inside_and_refuses_links_locked_names_and_odd_targets() {
        let d = tmp("apply");
        fs::write(d.join("keep.txt"), b"old").unwrap();
        let lim = Limits::default();
        let ok = |n: &str| !n.starts_with(".env");
        let del = |p: &str| Entry {
            path: p.into(),
            kind: Kind::Delete,
            mode: 0,
            data: vec![],
        };
        // New, replaced and removed files land; folders are created.
        let n = apply_changes(
            &d,
            &[
                file("keep.txt", b"new"),
                file("sub/x.txt", b"x"),
                del("keep.txt"),
            ],
            &lim,
            &ok,
        );
        assert_eq!(n.unwrap(), 3);
        assert!(!d.join("keep.txt").exists());
        assert_eq!(fs::read(d.join("sub/x.txt")).unwrap(), b"x");
        // A locked name is refused and nothing else in the same batch is applied.
        let r = apply_changes(
            &d,
            &[file("fresh.txt", b"1"), file("sub/.env", b"k")],
            &lim,
            &ok,
        );
        assert!(r.is_err());
        assert!(!d.join("fresh.txt").exists(), "all or nothing");
        // Escapes are refused.
        assert!(apply_changes(&d, &[file("../out.txt", b"1")], &lim, &ok).is_err());
        assert!(!d.parent().unwrap().join("out.txt").exists());
        // A folder cannot be removed as a file, nor a file written over a folder.
        assert!(apply_changes(&d, &[del("sub")], &lim, &ok).is_err());
        assert!(apply_changes(&d, &[file("sub", b"1")], &lim, &ok).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn applying_changes_never_follows_a_link() {
        let d = tmp("apply-link");
        let out = tmp("apply-link-out");
        std::os::unix::fs::symlink(&out, d.join("l")).unwrap();
        std::os::unix::fs::symlink(out.join("target"), d.join("f")).unwrap();
        let lim = Limits::default();
        let ok = |_: &str| true;
        assert!(apply_changes(&d, &[file("l/x.txt", b"1")], &lim, &ok).is_err());
        assert!(apply_changes(&d, &[file("f", b"1")], &lim, &ok).is_err());
        assert!(!out.join("x.txt").exists());
        assert!(!out.join("target").exists());
    }
}

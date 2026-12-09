//! Moving a file or folder to the Windows Recycle Bin (ADR-035). Never a permanent delete: the call
//! asks the shell to keep an undo copy (`FOF_ALLOWUNDO`), refuses drives that are not fixed local
//! disks (a removable or network drive has no Recycle Bin and the shell would delete for good), and
//! checks afterwards that the item is gone from where it was.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows_sys::Win32::UI::Shell::{
    SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
    SHFILEOPSTRUCTW,
};

/// The classic limit of the shell calls: the path and its terminator must fit in this many units.
const MAX_PATH: usize = 260;

fn other(m: &str) -> io::Error {
    io::Error::other(m.to_string())
}

/// `C:\a\b` from `\\?\C:\a\b` or `C:\a\b`; anything else (network, device, relative) is refused.
fn plain(path: &Path) -> io::Result<PathBuf> {
    let mut parts = path.components();
    let letter = match parts.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(l) | Prefix::VerbatimDisk(l) => l,
            _ => return Err(other("only a path on a local drive can be recycled")),
        },
        _ => return Err(other("the path must be absolute")),
    };
    let mut out = PathBuf::from(format!("{}:\\", char::from(letter)));
    for c in parts {
        match c {
            Component::RootDir => {}
            Component::Normal(n) => out.push(n),
            _ => return Err(other("the path is not in its plain form")),
        }
    }
    Ok(out)
}

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().collect()
}

/// Move `path` to the Recycle Bin of its drive.
pub fn recycle(path: &Path) -> io::Result<()> {
    let plain = plain(path)?;
    let mut from = wide(&plain);
    if from.len() + 2 > MAX_PATH {
        return Err(other("the path is too long for the Recycle Bin"));
    }
    // The drive's root: "C:" and a backslash.
    let mut root: Vec<u16> = plain
        .components()
        .next()
        .map_or_else(Vec::new, |c| c.as_os_str().encode_wide().collect());
    root.extend([u16::from(b'\\'), 0]);
    // SAFETY: `root` is a valid, NUL-terminated UTF-16 string that outlives the call.
    if unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_FIXED {
        return Err(other("only a fixed local drive has a Recycle Bin"));
    }
    // The list of names ends with two NULs.
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        hwnd: null_mut(),
        wFunc: FO_DELETE,
        pFrom: from.as_ptr(),
        pTo: null(),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16,
        fAnyOperationsAborted: 0,
        hNameMappings: null_mut(),
        lpszProgressTitle: null(),
    };
    // SAFETY: `op` is fully initialised, `pFrom` points to a double-NUL-terminated UTF-16 list that
    // outlives the call, and no window or progress title is given.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 {
        return Err(io::Error::other(format!("the shell refused ({code:#x})")));
    }
    if op.fAnyOperationsAborted != 0 || std::fs::symlink_metadata(&plain).is_ok() {
        return Err(other("the item is still there"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker() -> String {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!("jarvis-recycle-test-{}-{t}", std::process::id())
    }

    /// Look for an item of the Recycle Bin (`$R...`) whose content is `marker`, and remove it.
    fn find_in_bin(drive_root: &Path, marker: &str) -> bool {
        let bin = drive_root.join("$Recycle.Bin");
        for user in std::fs::read_dir(bin).into_iter().flatten().flatten() {
            for item in std::fs::read_dir(user.path())
                .into_iter()
                .flatten()
                .flatten()
            {
                let name = item.file_name().to_string_lossy().into_owned();
                if name.starts_with("$R")
                    && std::fs::read_to_string(item.path()).is_ok_and(|t| t == marker)
                {
                    let _ = std::fs::remove_file(item.path());
                    return true;
                }
            }
        }
        false
    }

    #[test]
    fn a_file_goes_to_the_recycle_bin_and_not_to_nothing() {
        let m = marker();
        let dir = std::env::temp_dir().join(&m);
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("da-cestinare.txt");
        std::fs::write(&f, &m).unwrap();
        let real = std::fs::canonicalize(&f).unwrap(); // `\\?\C:\...`: the verbatim form is accepted
        recycle(&real).unwrap();
        assert!(!f.exists());
        let root = plain(&real)
            .unwrap()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        assert!(
            find_in_bin(&root, &m),
            "the file must be in {}$Recycle.Bin",
            root.display()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_is_not_a_plain_local_path_is_refused_without_touching_anything() {
        assert!(recycle(Path::new("relative\\file.txt")).is_err());
        assert!(recycle(Path::new("\\\\server\\share\\file.txt")).is_err());
        assert!(recycle(Path::new("\\\\?\\UNC\\server\\share\\file.txt")).is_err());
        let long = format!("C:\\{}", "a\\".repeat(200));
        assert!(recycle(Path::new(&long)).is_err());
        assert!(recycle(Path::new("C:\\definitely\\not\\here\\x.txt")).is_err());
    }
}

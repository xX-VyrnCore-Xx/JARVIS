//! What the core keeps on disk that can safely go (ADR-047): half-finished downloads, the old versions of
//! files JARVIS replaced for you, and the results of commands you approved. The owner sees each with its size
//! in the Control Center and clears one at a time. Only these fixed folders inside the core's own data
//! folder are ever touched, links are removed but never followed, and nothing here can reach a file of yours.

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Size of everything under `p` in bytes; links count as nothing and are not followed. Bounded so a
/// strange folder cannot keep the core busy.
pub fn dir_size(p: &Path) -> u64 {
    fn walk(p: &Path, budget: &mut u32) -> u64 {
        let Ok(rd) = std::fs::read_dir(p) else {
            return 0;
        };
        let mut total = 0;
        for e in rd.flatten() {
            if *budget == 0 {
                return total;
            }
            *budget -= 1;
            let Ok(m) = std::fs::symlink_metadata(e.path()) else {
                continue;
            };
            if m.is_dir() {
                total += walk(&e.path(), budget);
            } else if m.is_file() {
                total += m.len();
            }
        }
        total
    }
    let mut budget = 200_000;
    walk(p, &mut budget)
}

/// Delete what is inside `p` (not `p` itself). A link is removed, never followed. Returns the bytes freed.
pub fn clear_dir(p: &Path) -> u64 {
    let before = dir_size(p);
    let Ok(rd) = std::fs::read_dir(p) else {
        return 0;
    };
    for e in rd.flatten() {
        let path = e.path();
        match std::fs::symlink_metadata(&path) {
            Ok(m) if m.is_dir() => {
                let _ = std::fs::remove_dir_all(&path);
            }
            Ok(_) => {
                let _ = std::fs::remove_file(&path);
            }
            Err(_) => {}
        }
    }
    before.saturating_sub(dir_size(p))
}

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

struct Item {
    id: &'static str,
    title: &'static str,
    note: &'static str,
}

const ITEMS: [Item; 3] = [
    Item { id: "downloads", title: "Unfinished downloads", note: "Pieces of voice models that did not finish. They are downloaded again if you retry." },
    Item { id: "old_versions", title: "Old versions of files", note: "Copies kept for 30 days of files JARVIS replaced for you. Clearing them means you can no longer go back to the old text." },
    Item { id: "run_results", title: "Results of commands", note: "The output of commands you approved. The commands themselves stay in the audit log." },
];

impl Core {
    fn storage_dir(&self, id: &str) -> Option<PathBuf> {
        match id {
            "old_versions" => Some(self.data_dir.join("trash")),
            "run_results" => Some(self.data_dir.join("runs")),
            _ => None,
        }
    }

    /// Each clearable thing with its size, and the whole size of the data folder.
    pub fn storage_view(&self) -> Value {
        let items: Vec<Value> = ITEMS
            .iter()
            .map(|i| {
                let bytes = if i.id == "downloads" {
                    self.models().map_or(0, |m| m.leftovers_bytes())
                } else {
                    self.storage_dir(i.id).map_or(0, |d| dir_size(&d))
                };
                json!({"id": i.id, "title": i.title, "note": i.note, "bytes": bytes})
            })
            .collect();
        json!({"items": items, "data_bytes": dir_size(&self.data_dir)})
    }

    /// Clear one of the fixed items. Returns the bytes freed. A download in progress is never touched.
    pub fn storage_clear(&self, id: &str) -> Result<Value, JarvisError> {
        self.admit()?;
        let freed = if id == "downloads" {
            let m = self
                .models()
                .ok_or_else(|| bad("voice models are not available"))?;
            m.clear_leftovers()
                .ok_or_else(|| bad("a download is running: wait for it to finish"))?
        } else {
            let dir = self.storage_dir(id).ok_or_else(|| bad("unknown item"))?;
            clear_dir(&dir)
        };
        self.audit_tool("storage.clear", id, "allowed", "OK");
        Ok(json!({"id": id, "freed": freed}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jarvis-storage-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn it_counts_and_clears_files_and_folders_but_keeps_the_folder_itself() {
        let d = tmp("clear");
        std::fs::write(d.join("a.bin"), vec![0u8; 1000]).unwrap();
        std::fs::create_dir_all(d.join("sub/deeper")).unwrap();
        std::fs::write(d.join("sub/deeper/b.bin"), vec![0u8; 500]).unwrap();
        assert_eq!(dir_size(&d), 1500);
        assert_eq!(clear_dir(&d), 1500);
        assert!(d.is_dir());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        assert_eq!(clear_dir(&d.join("missing")), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_removed_and_what_it_points_to_is_left_alone() {
        let outside = tmp("outside");
        std::fs::write(outside.join("precious.txt"), b"keep me").unwrap();
        let d = tmp("link");
        std::os::unix::fs::symlink(&outside, d.join("shortcut")).unwrap();
        assert_eq!(dir_size(&d), 0, "a link counts as nothing");
        clear_dir(&d);
        assert!(!d.join("shortcut").exists());
        assert_eq!(
            std::fs::read(outside.join("precious.txt")).unwrap(),
            b"keep me"
        );
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&outside);
    }
}

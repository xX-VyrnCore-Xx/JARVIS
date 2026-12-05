//! Is there a newer JARVIS release? (ADR-026.) One read-only request to the GitHub API for the latest
//! release of this project (fixed path, no user content), through the same allow-listed transport as the
//! GitHub connector. The answer is only compared with the running version and shown; nothing is
//! downloaded or installed by the core. `update_open` shows the release page in the browser, where the
//! owner downloads the disk image (signed, see RELEASES.md).

use crate::Core;
use jarvis_contracts::{ErrorCode, JarvisError};
use serde_json::{json, Value};

const LATEST: &str = "/repos/xX-VyrnCore-Xx/JARVIS/releases/latest";
const PAGE: &str = "https://github.com/xX-VyrnCore-Xx/JARVIS/releases/latest";

/// `v1.2.3` or `1.2.3` as numbers; anything else is not a version.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let mut it = s.trim().trim_start_matches('v').split('.');
    let v = (
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    );
    it.next().is_none().then_some(v)
}

impl Core {
    pub fn update_check(&self) -> Result<Value, JarvisError> {
        let v = self.github_get_with(LATEST, false)?;
        let tag: String = v["tag_name"]
            .as_str()
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_control())
            .take(30)
            .collect();
        let latest = parse_version(&tag).ok_or_else(|| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                "GitHub sent a release without a readable version",
            )
        })?;
        let current_text = env!("CARGO_PKG_VERSION");
        let current = parse_version(current_text).unwrap_or((0, 0, 0));
        Ok(json!({
            "current": current_text, "latest": tag.trim_start_matches('v'),
            "available": latest > current, "page": PAGE,
        }))
    }

    /// Shows the fixed release page in the default browser (macOS `open`); nothing else can be opened.
    pub fn update_open(&self) -> Result<Value, JarvisError> {
        #[cfg(target_os = "macos")]
        {
            std::process::Command::new("/usr/bin/open")
                .arg(PAGE)
                .status()
                .map_err(|_| {
                    JarvisError::new(ErrorCode::CapabilityUnavailable, "cannot open the browser")
                })?;
        }
        Ok(json!({"page": PAGE}))
    }
}

#[cfg(test)]
mod tests {
    use super::parse_version;

    #[test]
    fn versions_compare_as_numbers_and_junk_is_refused() {
        assert_eq!(parse_version("v0.2.10"), Some((0, 2, 10)));
        assert!(parse_version("v0.2.10") > parse_version("0.2.9"));
        for bad in ["", "v1", "1.2", "1.2.3.4", "v1.x.3", "latest"] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
    }
}

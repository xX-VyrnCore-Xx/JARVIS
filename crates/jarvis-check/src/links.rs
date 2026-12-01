//! REQ-DEVELOPMENT-002: relative markdown links must resolve.

use crate::registry::md_files;
use std::fs;
use std::path::Path;

pub fn check(root: &Path) -> Vec<String> {
    let mut errs = Vec::new();
    for f in md_files(root) {
        let text = fs::read_to_string(&f).unwrap_or_default();
        let dir = f.parent().unwrap_or(root);
        let mut rest = text.as_str();
        while let Some(i) = rest.find("](") {
            rest = &rest[i + 2..];
            let Some(end) = rest.find(')') else { break };
            let target = rest[..end].split_whitespace().next().unwrap_or("");
            if target.is_empty()
                || target.starts_with('#')
                || target.contains("://")
                || target.starts_with("mailto:")
            {
                continue;
            }
            let path = target.split('#').next().unwrap_or("");
            if !dir.join(path).exists() {
                errs.push(format!(
                    "{}: broken link '{target}'",
                    f.strip_prefix(root).unwrap_or(&f).display()
                ));
            }
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    #[test]
    fn test_development_002_detects_broken_link() {
        let r = tmp();
        write(
            &r,
            "a.md",
            "[ok](b.md#x) [ext](https://e.com) [bad](missing.md) [anchor](#top)",
        );
        write(&r, "b.md", "x");
        let e = check(&r);
        assert_eq!(e.len(), 1);
        assert!(e[0].contains("missing.md"));
    }

    #[test]
    fn real_repository_links_resolve() {
        assert_eq!(check(&repo_root()), Vec::<String>::new());
    }
}

//! SBOM and dependency-lock policy (REQ-SECURITY-004): a CycloneDX 1.5 JSON bill of materials from
//! Cargo.lock, uv.lock and pnpm-lock.yaml, and a gate that rejects unlocked or untrusted sources.

use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Component {
    pub ecosystem: &'static str,
    pub name: String,
    pub version: String,
    pub hash: Option<String>,
}

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// The workspace lock (required) and the desktop shell's own lock (a separate Cargo workspace), whose
/// dependencies are held to the same rules: registry only, with checksums.
fn cargo(root: &Path) -> Result<(Vec<Component>, Vec<String>), String> {
    let (mut all, mut problems) = cargo_at(root, "Cargo.lock", true)?;
    let (a, p) = cargo_at(root, "apps/desktop/src-tauri/Cargo.lock", false)?;
    all.extend(a);
    problems.extend(p);
    Ok((all, problems))
}

fn cargo_at(
    root: &Path,
    rel: &str,
    required: bool,
) -> Result<(Vec<Component>, Vec<String>), String> {
    let text = match fs::read_to_string(root.join(rel)) {
        Ok(t) => t,
        Err(_) if !required => return Ok((vec![], vec![])),
        Err(e) => return Err(format!("{rel}: {e}")),
    };
    let v: toml::Value = toml::from_str(&text).map_err(|e| format!("{rel}: {e}"))?;
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    for p in v
        .get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
    {
        let name = p
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let version = p
            .get("version")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let source = p.get("source").and_then(|x| x.as_str());
        let checksum = p
            .get("checksum")
            .and_then(|x| x.as_str())
            .map(str::to_string);
        match source {
            None if !name.starts_with("jarvis-") => problems.push(format!(
                "{rel}: {name} has no source and is not a workspace crate"
            )),
            Some(s) if s != CRATES_IO => {
                problems.push(format!("{rel}: {name} comes from untrusted source {s}"))
            }
            Some(_) if checksum.as_deref().is_none_or(|c| c.len() != 64) => {
                problems.push(format!("{rel}: {name} {version} lacks a checksum"))
            }
            _ => {}
        }
        out.push(Component {
            ecosystem: "cargo",
            name,
            version,
            hash: checksum,
        });
    }
    Ok((out, problems))
}

fn uv(root: &Path) -> Result<(Vec<Component>, Vec<String>), String> {
    let path = root.join("services/cognition/uv.lock");
    let Ok(text) = fs::read_to_string(&path) else {
        return Ok((vec![], vec![]));
    };
    let v: toml::Value = toml::from_str(&text).map_err(|e| format!("uv.lock: {e}"))?;
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    for p in v
        .get("package")
        .and_then(|p| p.as_array())
        .into_iter()
        .flatten()
    {
        let name = p
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let version = p
            .get("version")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let src = p.get("source");
        if src.and_then(|s| s.get("git")).is_some() || src.and_then(|s| s.get("url")).is_some() {
            problems.push(format!("uv.lock: {name} uses a git or URL source"));
        }
        out.push(Component {
            ecosystem: "pypi",
            name,
            version,
            hash: None,
        });
    }
    Ok((out, problems))
}

fn pnpm(root: &Path) -> (Vec<Component>, Vec<String>) {
    let Ok(text) = fs::read_to_string(root.join("apps/desktop/pnpm-lock.yaml")) else {
        return (vec![], vec![]);
    };
    let (mut out, mut problems) = (Vec::new(), Vec::new());
    let (mut in_packages, mut current): (bool, Option<(String, String, bool)>) = (false, None);
    let flush = |cur: &mut Option<(String, String, bool)>,
                 out: &mut Vec<Component>,
                 problems: &mut Vec<String>| {
        if let Some((name, version, has_integrity)) = cur.take() {
            if !has_integrity {
                problems.push(format!(
                    "pnpm-lock.yaml: {name}@{version} lacks an integrity hash"
                ));
            }
            out.push(Component {
                ecosystem: "npm",
                name,
                version,
                hash: None,
            });
        }
    };
    for line in text.lines() {
        if !line.starts_with(' ') && !line.is_empty() {
            flush(&mut current, &mut out, &mut problems);
            in_packages = line.starts_with("packages:");
            continue;
        }
        if !in_packages {
            continue;
        }
        if line.starts_with("  ") && !line.starts_with("    ") && line.trim_end().ends_with(':') {
            flush(&mut current, &mut out, &mut problems);
            let id = line.trim().trim_end_matches(':').trim_matches('\'');
            if let Some(at) = id.rfind('@').filter(|&i| i > 0) {
                current = Some((id[..at].to_string(), id[at + 1..].to_string(), false));
            }
        } else if line.contains("integrity:") {
            if let Some(c) = current.as_mut() {
                c.2 = true;
            }
        }
    }
    flush(&mut current, &mut out, &mut problems);
    (out, problems)
}

pub fn components(root: &Path) -> Result<(Vec<Component>, Vec<String>), String> {
    let (mut all, mut problems) = cargo(root)?;
    let (u, up) = uv(root)?;
    let (n, np) = pnpm(root);
    all.extend(u);
    all.extend(n);
    problems.extend(up);
    problems.extend(np);
    all.sort();
    all.dedup();
    Ok((all, problems))
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o + "\""
}

fn purl(c: &Component) -> String {
    let enc = |s: &str| s.replace('@', "%40");
    format!("pkg:{}/{}@{}", c.ecosystem, enc(&c.name), c.version)
}

/// Deterministic CycloneDX document (no timestamp, so identical locks give identical bytes).
pub fn cyclonedx(root: &Path, app_version: &str) -> Result<String, String> {
    let (comps, _) = components(root)?;
    let mut s = String::from(
        "{\n  \"bomFormat\": \"CycloneDX\",\n  \"specVersion\": \"1.5\",\n  \"version\": 1,\n",
    );
    s += &format!("  \"metadata\": {{\"component\": {{\"type\": \"application\", \"name\": \"jarvis\", \"version\": {}}}}},\n  \"components\": [\n", json_str(app_version));
    let items: Vec<String> = comps
        .iter()
        .map(|c| {
            let hashes = c.hash.as_ref().map_or(String::new(), |h| format!(", \"hashes\": [{{\"alg\": \"SHA-256\", \"content\": {}}}]", json_str(h)));
            format!("    {{\"type\": \"library\", \"name\": {}, \"version\": {}, \"purl\": {}{hashes}}}", json_str(&c.name), json_str(&c.version), json_str(&purl(c)))
        })
        .collect();
    s += &items.join(",\n");
    s += "\n  ]\n}\n";
    Ok(s)
}

/// Gate: every third-party dependency is locked, hashed and from the trusted registry.
pub fn check(root: &Path) -> Vec<String> {
    match components(root) {
        Ok((comps, problems)) if comps.is_empty() => [
            problems,
            vec!["no components found: lockfiles missing".into()],
        ]
        .concat(),
        Ok((_, problems)) => problems,
        Err(e) => vec![e],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::*;

    const CARGO_OK: &str = "version = 4\n[[package]]\nname = \"jarvis-core\"\nversion = \"0.0.1\"\n[[package]]\nname = \"sha2\"\nversion = \"0.10.9\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n";

    #[test]
    fn test_security_004_dependency_gate_rejects_unlocked_and_untrusted_sources() {
        let r = tmp();
        write(&r, "Cargo.lock", CARGO_OK);
        assert!(check(&r).is_empty());
        let bad = [
            CARGO_OK.replace(
                "registry+https://github.com/rust-lang/crates.io-index",
                "git+https://example.com/evil#abc",
            ),
            CARGO_OK.replace(
                "checksum = \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n",
                "",
            ),
            format!("{CARGO_OK}[[package]]\nname = \"mystery\"\nversion = \"1.0.0\"\n"),
            CARGO_OK.replace(
                "registry+https://github.com/rust-lang/crates.io-index",
                "registry+https://evil.example/index",
            ),
        ];
        for (i, b) in bad.iter().enumerate() {
            write(&r, "Cargo.lock", b);
            assert!(!check(&r).is_empty(), "case {i} must be rejected");
        }
        write(&r, "Cargo.lock", CARGO_OK);
        write(&r, "apps/desktop/pnpm-lock.yaml", "lockfileVersion: '9.0'\npackages:\n\n  react@19.3.1:\n    resolution: {integrity: sha512-abc}\n\n  evil@1.0.0:\n    resolution: {tarball: https://x}\n\nsnapshots:\n  react@19.3.1: {}\n");
        let e = check(&r);
        assert!(
            e.iter()
                .any(|m| m.contains("evil@1.0.0") && m.contains("integrity")),
            "{e:?}"
        );
        write(
            &r,
            "apps/desktop/pnpm-lock.yaml",
            "packages:\n  react@19.3.1:\n    resolution: {integrity: sha512-abc}\n",
        );
        write(
            &r,
            "services/cognition/uv.lock",
            "[[package]]\nname = \"left\"\nversion = \"1\"\nsource = { git = \"https://x/y\" }\n",
        );
        assert!(check(&r).iter().any(|m| m.contains("git or URL")));
        assert!(!check(&tmp()).is_empty(), "missing lockfiles are an error");
    }

    #[test]
    fn the_desktop_shells_own_lock_is_held_to_the_same_rules() {
        let r = tmp();
        write(&r, "Cargo.lock", CARGO_OK);
        write(
            &r,
            "apps/desktop/pnpm-lock.yaml",
            "packages:\n  react@19.3.1:\n    resolution: {integrity: sha512-abc}\n",
        );
        assert!(check(&r).is_empty(), "{:?}", check(&r));
        write(
            &r,
            "apps/desktop/src-tauri/Cargo.lock",
            "[[package]]\nname = \"webby\"\nversion = \"1.0.0\"\nsource = \"git+https://example.com/webby\"\n",
        );
        let e = check(&r);
        assert!(
            e.iter()
                .any(|m| m.contains("src-tauri/Cargo.lock") && m.contains("untrusted source")),
            "{e:?}"
        );
        write(
            &r,
            "apps/desktop/src-tauri/Cargo.lock",
            "[[package]]\nname = \"webby\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        );
        assert!(check(&r).iter().any(|m| m.contains("lacks a checksum")));
    }

    #[test]
    fn sbom_is_deterministic_valid_json_and_matches_the_locks() {
        let r = tmp();
        write(&r, "Cargo.lock", CARGO_OK);
        write(
            &r,
            "apps/desktop/pnpm-lock.yaml",
            "packages:\n  '@types/react@19.3.3':\n    resolution: {integrity: sha512-x}\n",
        );
        let a = cyclonedx(&r, "1.0.0").unwrap();
        assert_eq!(a, cyclonedx(&r, "1.0.0").unwrap());
        let v: serde_json::Value = serde_json::from_str(&a).expect("valid JSON");
        assert_eq!(
            (v["bomFormat"].as_str(), v["specVersion"].as_str()),
            (Some("CycloneDX"), Some("1.5"))
        );
        let comps = v["components"].as_array().unwrap();
        let sha = comps.iter().find(|c| c["name"] == "sha2").unwrap();
        assert_eq!(
            (sha["version"].as_str(), sha["purl"].as_str()),
            (Some("0.10.9"), Some("pkg:cargo/sha2@0.10.9"))
        );
        assert_eq!(sha["hashes"][0]["alg"], "SHA-256");
        assert!(comps
            .iter()
            .any(|c| c["purl"] == "pkg:npm/%40types/react@19.3.3"));
        assert_eq!(json_str("a\"b\\c\n"), "\"a\\\"b\\\\c\\u000a\"");
    }

    #[test]
    fn real_repository_dependencies_are_locked_and_the_sbom_lists_known_crates() {
        let root = repo_root();
        assert_eq!(check(&root), Vec::<String>::new());
        let v: serde_json::Value = serde_json::from_str(&cyclonedx(&root, "x").unwrap()).unwrap();
        let names: Vec<&str> = v["components"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c["name"].as_str())
            .collect();
        for want in [
            "sha2",
            "prost",
            "tokio",
            "rusqlite",
            "chacha20poly1305",
            "ed25519-dalek",
            "react",
            "typescript",
        ] {
            assert!(names.contains(&want), "SBOM lacks {want}");
        }
    }
}

//! Repository gates for M0: registry coverage, doc links, secret scan, ADR lock, artifact manifest.

mod adr;
mod advisories;
mod eval;
mod links;
mod manifest;
mod perf;
mod registry;
mod sbom;
mod secrets;
#[cfg(test)]
mod testutil;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;

/// Value following `--name` in the argument list.
fn opt(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Generate a release signing key: the private seed goes to a new 0600 file, the public key is printed.
fn keygen(path: &std::path::Path) -> bool {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let (sk, pk) = jarvis_security::provenance::generate();
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut f| writeln!(f, "{sk}"))
    {
        Ok(()) => {
            println!(
                "private key written to {} (0600, never commit it)\npublic key: {pk}",
                path.display()
            );
            true
        }
        Err(e) => report("keygen", vec![format!("{}: {e}", path.display())]),
    }
}

/// The public key of a key file made by `keygen`. A key file that others can read is refused, as it is
/// everywhere else the key is used.
fn pubkey_of(path: &std::path::Path) -> Result<String, String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .permissions()
        .mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{} must not be readable by others (chmod 600)",
            path.display()
        ));
    }
    let seed = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    jarvis_security::provenance::public_of(seed.trim()).map_err(|e| e.message)
}

fn report(name: &str, problems: Vec<String>) -> bool {
    if problems.is_empty() {
        println!("PASS {name}");
        true
    } else {
        println!("FAIL {name}");
        for p in &problems {
            println!("  - {p}");
        }
        false
    }
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut root = PathBuf::from(".");
    if let Some(i) = args.iter().position(|a| a == "--root") {
        if i + 1 < args.len() {
            root = PathBuf::from(args.remove(i + 1));
            args.remove(i);
        }
    }
    let cmd = args.first().map(String::as_str).unwrap_or("all");
    let arg1 = args.get(1).cloned();
    let ok = match cmd {
        "registry" => report("registry", registry::check(&root)),
        "milestone" => match arg1 {
            Some(m) => report("milestone gate", registry::milestone_gate(&root, &m)),
            None => report("milestone", vec!["usage: milestone M0".into()]),
        },
        "docs-status" => report("docs-status", registry::sync_status(&root, args.iter().any(|a| a == "--write"))),
        "links" => report("links", links::check(&root)),
        "secrets" => match arg1.as_deref() {
            Some("--dir") => report(
                "secrets (release dir)",
                args.get(2).map_or_else(|| vec!["usage: secrets --dir <dir>".into()], |d| secrets::check_dir(&PathBuf::from(d))),
            ),
            other => report("secrets", secrets::check(&root, other == Some("--history"))),
        },
        "adr" => report("adr", adr::check(&root)),
        "adr-lock" => match adr::write_lock(&root) {
            Ok(n) => {
                println!("wrote ADR.lock for {n} accepted ADRs (owner approval required to commit changes)");
                true
            }
            Err(e) => report("adr-lock", vec![e]),
        },
        "manifest" => match arg1 {
            Some(d) => {
                let version = opt(&args, "--version").unwrap_or_else(|| "0.0.0-dev".into());
                let key = opt(&args, "--key").map(PathBuf::from);
                match manifest::write(&PathBuf::from(d), &version, key.as_deref()) {
                    Ok(n) => {
                        println!("wrote SHA256SUMS for {n} files; release {version} is {}", if key.is_some() { "SIGNED" } else { "UNSIGNED" });
                        true
                    }
                    Err(e) => report("manifest", vec![e]),
                }
            }
            None => report("manifest", vec!["usage: manifest <dir> [--version V] [--key KEYFILE]".into()]),
        },
        "advisories" => match arg1.as_deref() {
            Some("chunks") => match advisories::chunks(&root) {
                Ok(n) => {
                    println!("{n}");
                    true
                }
                Err(e) => report("advisories", vec![e]),
            },
            Some("queries") => match args.get(2).and_then(|i| i.parse().ok()).ok_or_else(|| "usage: advisories queries <chunk>".to_string()).and_then(|i| advisories::queries(&root, i)) {
                Ok(q) => {
                    println!("{q}");
                    true
                }
                Err(e) => report("advisories", vec![e]),
            },
            Some("check") => {
                let allow = opt(&args, "--allow").map(|p| std::fs::read_to_string(p).unwrap_or_default());
                let files: Vec<String> = args.iter().skip(2).filter(|a| !a.starts_with("--")).filter(|a| Some(a.as_str()) != opt(&args, "--allow").as_deref()).cloned().collect();
                match advisories::read_all(&files) {
                    Ok(texts) => report("advisories", advisories::check(&root, &texts, allow.as_deref(), advisories::today())),
                    Err(e) => report("advisories", vec![e]),
                }
            }
            _ => report("advisories", vec!["usage: advisories chunks | queries <chunk> | check <response-files...> [--allow FILE]".into()]),
        },
        // The public key of a release key file, for the repository variable that names who is trusted.
        "pubkey" => match arg1 {
            Some(f) => match pubkey_of(std::path::Path::new(&f)) {
                Ok(pk) => {
                    println!("{pk}");
                    true
                }
                Err(e) => report("pubkey", vec![e]),
            },
            None => report("pubkey", vec!["usage: pubkey <private-key-file>".into()]),
        },
        "keygen" => match arg1 {
            Some(f) => keygen(&PathBuf::from(f)),
            None => report("keygen", vec!["usage: keygen <private-key-file>".into()]),
        },
        "sbom" => match sbom::cyclonedx(&root, &opt(&args, "--version").unwrap_or_else(|| "0.0.0-dev".into())) {
            Ok(j) => {
                print!("{j}");
                true
            }
            Err(e) => report("sbom", vec![e]),
        },
        "perf" => match (args.get(1), args.get(2)) {
            (Some(r), Some(p)) => report("perf budgets", perf::check(&PathBuf::from(r), &PathBuf::from(p))),
            _ => report("perf", vec!["usage: perf <report.txt> <profile.toml>".into()]),
        },
        "deps" => report("deps", sbom::check(&root)),
        "eval" => match (args.get(1), args.get(2)) {
            (Some(b), Some(c)) => {
                let t = args
                    .iter()
                    .position(|a| a == "--threshold")
                    .and_then(|i| args.get(i + 1))
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0.01);
                report("eval gate", eval::compare(&PathBuf::from(b), &PathBuf::from(c), t))
            }
            _ => report("eval gate", vec!["usage: eval <baseline.csv> <candidate.csv> [--threshold X]".into()]),
        },
        "update" => match (args.get(1), args.get(2)) {
            (Some(n), Some(i)) => {
                let policy = update::Policy { trust: opt(&args, "--trust"), allow_unsigned: args.iter().any(|a| a == "--allow-unsigned") };
                match update::apply(&PathBuf::from(n), &PathBuf::from(i), &policy) {
                    Ok(()) => {
                        println!("update applied; previous version kept at <install>.prev");
                        true
                    }
                    Err(e) => report("update rejected (installed version untouched)", e),
                }
            }
            _ => report("update", vec!["usage: update <new_dir> <install_dir> [--trust PUBKEY] [--allow-unsigned]".into()]),
        },
        "verify" => match arg1 {
            Some(d) => {
                let dir = PathBuf::from(d);
                let mut errs = manifest::verify(&dir);
                if let Some(pk) = opt(&args, "--trust") {
                    if let Err(e) = manifest::verify_signature(&dir, &pk) {
                        errs.push(e);
                    }
                }
                report("verify", errs)
            }
            None => report("verify", vec!["usage: verify <dir> [--trust PUBKEY]".into()]),
        },
        "all" => {
            let a = report("registry", registry::check(&root));
            let b = report("links", links::check(&root));
            let c = report("secrets", secrets::check(&root, false));
            let d = report("adr", adr::check(&root));
            let e = report("docs-status", registry::sync_status(&root, false));
            let f = report("deps", sbom::check(&root));
            a && b && c && d && e && f
        }
        _ => report(
            "usage",
            vec!["jarvis-check [--root DIR] registry|docs-status [--write]|eval B C|update NEW INSTALL [--trust PK] [--allow-unsigned]|milestone Mn|links|secrets [--history|--dir D]|adr|adr-lock|manifest DIR [--version V] [--key F]|keygen F|pubkey F|advisories ...|sbom|deps|perf REPORT PROFILE|verify DIR [--trust PK]|all".into()],
        ),
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

#[cfg(test)]
mod key_tests {
    use super::pubkey_of;
    use std::os::unix::fs::PermissionsExt;

    fn file(tag: &str, content: &str, mode: u32) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("jpub-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_file(&p);
        std::fs::write(&p, content).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    }

    #[test]
    fn the_public_key_of_a_key_file_is_the_one_keygen_printed_and_loose_files_are_refused() {
        let (sk, pk) = jarvis_security::provenance::generate();
        assert_eq!(
            pubkey_of(&file("ok", &format!("{sk}\n"), 0o600)).unwrap(),
            pk
        );
        assert!(pubkey_of(&file("loose", &format!("{sk}\n"), 0o644))
            .unwrap_err()
            .contains("readable by others"));
        assert!(pubkey_of(&file("junk", "not a key\n", 0o600)).is_err());
        assert!(pubkey_of(&file("empty", "", 0o600)).is_err());
        assert!(pubkey_of(std::path::Path::new("/nonexistent/key")).is_err());
    }
}

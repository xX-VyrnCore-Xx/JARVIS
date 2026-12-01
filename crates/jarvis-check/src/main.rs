//! Repository gates for M0: registry coverage, doc links, secret scan, ADR lock, artifact manifest.

mod adr;
mod eval;
mod links;
mod manifest;
mod registry;
mod secrets;
#[cfg(test)]
mod testutil;
mod update;

use std::path::PathBuf;
use std::process::ExitCode;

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
            Some(d) => match manifest::write(&PathBuf::from(d)) {
                Ok(n) => {
                    println!("wrote SHA256SUMS for {n} files; build marked UNSIGNED");
                    true
                }
                Err(e) => report("manifest", vec![e]),
            },
            None => report("manifest", vec!["usage: manifest <dir>".into()]),
        },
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
            (Some(n), Some(i)) => match update::apply(&PathBuf::from(n), &PathBuf::from(i)) {
                Ok(()) => {
                    println!("update applied; previous version kept at <install>.prev");
                    true
                }
                Err(e) => report("update rejected (installed version untouched)", e),
            },
            _ => report("update", vec!["usage: update <new_dir> <install_dir>".into()]),
        },
        "verify" => match arg1 {
            Some(d) => report("verify", manifest::verify(&PathBuf::from(d))),
            None => report("verify", vec!["usage: verify <dir>".into()]),
        },
        "all" => {
            let a = report("registry", registry::check(&root));
            let b = report("links", links::check(&root));
            let c = report("secrets", secrets::check(&root, false));
            let d = report("adr", adr::check(&root));
            let e = report("docs-status", registry::sync_status(&root, false));
            a && b && c && d && e
        }
        _ => report(
            "usage",
            vec!["jarvis-check [--root DIR] registry|docs-status [--write]|eval B C|update NEW INSTALL|milestone Mn|links|secrets [--history]|adr|adr-lock|manifest DIR|verify DIR|all".into()],
        ),
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

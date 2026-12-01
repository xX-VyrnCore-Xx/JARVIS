//! Repository gates for M0: registry coverage, doc links, secret scan, ADR lock, artifact manifest.

mod adr;
mod links;
mod manifest;
mod registry;
mod secrets;
#[cfg(test)]
mod testutil;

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
        "verify" => match arg1 {
            Some(d) => report("verify", manifest::verify(&PathBuf::from(d))),
            None => report("verify", vec!["usage: verify <dir>".into()]),
        },
        "all" => {
            let a = report("registry", registry::check(&root));
            let b = report("links", links::check(&root));
            let c = report("secrets", secrets::check(&root, false));
            let d = report("adr", adr::check(&root));
            a && b && c && d
        }
        _ => report(
            "usage",
            vec!["jarvis-check [--root DIR] registry|milestone Mn|links|secrets [--history]|adr|adr-lock|manifest DIR|verify DIR|all".into()],
        ),
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

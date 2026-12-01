//! M0 smoke binary. Not the product CLI: validates toolchain, config and capability matrix.

use jarvis_platform::{check, Action, Platform};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("version") | None => {
            // Build provenance is explicit: M0 artifacts are never signed.
            println!(
                "jarvis {} UNSIGNED (M0 foundation, {}-{})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH
            );
            ExitCode::SUCCESS
        }
        Some("config-check") => match args.get(1) {
            Some(path) => match std::fs::read_to_string(path) {
                Ok(text) => match if path.contains("profiles/") {
                    jarvis_config::load_profile(&text).map(|_| ())
                } else {
                    jarvis_config::load(&text).map(|_| ())
                } {
                    Ok(_) => {
                        println!("config OK");
                        ExitCode::SUCCESS
                    }
                    Err(e) => fail(&e.to_string()),
                },
                Err(e) => fail(&format!("cannot read config: {e}")),
            },
            None => fail("usage: jarvis config-check <path>"),
        },
        Some("capability") => {
            let (Some(p), Some(a)) = (args.get(1), args.get(2)) else {
                return fail("usage: jarvis capability <platform> <action>");
            };
            let result = Platform::parse(p)
                .and_then(|p| Action::parse(a).map(|a| (p, a)))
                .and_then(|(p, a)| check(p, a));
            match result {
                Ok(()) => {
                    println!("available");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e.to_string()),
            }
        }
        Some(_) => {
            fail("usage: jarvis [version|config-check <path>|capability <platform> <action>]")
        }
    }
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("{msg}");
    ExitCode::from(1)
}

//! M0 smoke binary. Not the product CLI: validates toolchain, config and capability matrix.

use jarvis_platform::{check, Action, Platform};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("version") | None => {
            // Build provenance is explicit: M0 artifacts are never signed.
            println!(
                "jarvis {} development build ({}-{}); signing status is in the release manifest",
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
        Some("eval-run") => {
            print!("{}", jarvis_companion::eval::to_csv(&jarvis_companion::eval::run()));
            ExitCode::SUCCESS
        }
        Some("demo") => demo(args.get(1).is_some_and(|a| a == "--offline")),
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
            fail("usage: jarvis [version|demo [--offline]|eval-run|config-check <path>|capability <platform> <action>]")
        }
    }
}

/// Offline-capable demo: conversation, provider switch, supervised task, capability report.
fn demo(offline: bool) -> ExitCode {
    use jarvis_companion::*;
    let mut c = Companion::new(
        Identity::default(),
        Box::new(MockProvider::local("mock-local-a")),
    );
    c.set_online(!offline);
    let say = |c: &mut Companion, t: &str| match c.say(t) {
        Ok(r) => println!("{r}"),
        Err(e) => println!("{e}"),
    };
    say(&mut c, "hello");
    c.switch_provider(Box::new(MockProvider::local("mock-local-b")));
    say(&mut c, "still you?");
    c.switch_provider(Box::new(MockProvider::cloud("mock-cloud")));
    say(&mut c, "use the cloud");
    let mut s = Supervisor::default();
    let t = s.submit(LocalAction::CountWords("supervised local task".into()));
    println!("task {t} pending (executions={})", s.executions());
    match s.approve(t) {
        Ok(r) => println!("task {t} approved: {r}"),
        Err(e) => println!("{e}"),
    }
    for (n, a) in c.capabilities() {
        println!("capability {n}: {a:?}");
    }
    ExitCode::SUCCESS
}

fn fail(msg: &str) -> ExitCode {
    eprintln!("{msg}");
    ExitCode::from(1)
}

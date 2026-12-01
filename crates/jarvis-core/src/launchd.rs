//! launchd user-agent definition (REQ-SYSTEM-CORE-001). Generation only: installing or loading a
//! service changes the user's system and is an explicit owner action, never done by tests.

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn plist(label: &str, program: &str, args: &[&str], log_dir: &str) -> String {
    let argv: String = std::iter::once(program)
        .chain(args.iter().copied())
        .map(|a| format!("    <string>{}</string>\n", esc(a)))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{}</string>\n  <key>ProgramArguments</key>\n  <array>\n{argv}  </array>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\n  <key>ProcessType</key><string>Background</string>\n  <key>StandardOutPath</key><string>{}/jarvisd.out</string>\n  <key>StandardErrorPath</key><string>{}/jarvisd.err</string>\n</dict>\n</plist>\n",
        esc(label),
        esc(log_dir),
        esc(log_dir)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_contains_keepalive() {
        let p = plist(
            "dev.jarvis.core",
            "/opt/jarvisd",
            &["--data", "/a&b"],
            "/tmp/l",
        );
        assert!(p.contains("/a&amp;b") && p.contains("KeepAlive") && p.contains("RunAtLoad"));
    }
}

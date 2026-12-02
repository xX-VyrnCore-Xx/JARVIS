//! launchd user agent for the core (REQ-SYSTEM-CORE-001). Generating the definition is always safe;
//! installing and loading it changes the user's login session and is an explicit owner action: the
//! `jarvisd service install` command refuses without `--yes`, and no test loads anything into launchd.
//! `launchctl` is behind a trait so every step can be checked with a recorder.

use jarvis_contracts::{ErrorCode, JarvisError};
use std::path::{Path, PathBuf};

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn bad(m: &str) -> JarvisError {
    JarvisError::new(ErrorCode::InvalidArgument, m)
}

#[derive(Debug, Clone)]
pub struct Service {
    /// Reverse-DNS style label, which is also the plist's file name.
    pub label: String,
    pub program: PathBuf,
    pub args: Vec<String>,
    pub log_dir: PathBuf,
}

impl Service {
    /// Everything that ends up in the plist or in a path is checked first.
    pub fn validate(&self) -> Result<(), JarvisError> {
        let l = &self.label;
        if l.is_empty()
            || l.len() > 100
            || !l
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
            || l.starts_with('.')
            || l.contains("..")
        {
            return Err(bad(
                "the label is 1-100 characters of letters, digits, dots and dashes",
            ));
        }
        if !self.program.is_absolute() || !self.log_dir.is_absolute() {
            return Err(bad(
                "the program and the log directory must be absolute paths",
            ));
        }
        if self.args.len() > 32
            || self
                .args
                .iter()
                .chain([
                    &self.program.to_string_lossy().into_owned(),
                    &self.log_dir.to_string_lossy().into_owned(),
                ])
                .any(|a| a.chars().any(char::is_control) || a.len() > 1024)
        {
            return Err(bad(
                "arguments are limited in number and length and may not contain control characters",
            ));
        }
        Ok(())
    }

    /// The agent definition: starts at login, is restarted when it dies (but not after a clean exit),
    /// not more often than every ten seconds, and creates files that only the user can read.
    pub fn plist(&self) -> String {
        let argv: String = std::iter::once(self.program.to_string_lossy().into_owned())
            .chain(self.args.iter().cloned())
            .map(|a| format!("    <string>{}</string>\n", esc(&a)))
            .collect();
        let log = esc(&self.log_dir.to_string_lossy());
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{}</string>\n  <key>ProgramArguments</key>\n  <array>\n{argv}  </array>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>\n  <key>ThrottleInterval</key><integer>10</integer>\n  <key>ExitTimeOut</key><integer>20</integer>\n  <key>Umask</key><integer>63</integer>\n  <key>ProcessType</key><string>Background</string>\n  <key>StandardOutPath</key><string>{log}/jarvisd.out</string>\n  <key>StandardErrorPath</key><string>{log}/jarvisd.err</string>\n</dict>\n</plist>\n",
            esc(&self.label)
        )
    }
}

/// Where launchd looks for a user's agents.
pub fn agent_path(home: &Path, label: &str) -> PathBuf {
    home.join("Library/LaunchAgents")
        .join(format!("{label}.plist"))
}

pub trait Launchctl {
    fn run(&self, args: &[&str]) -> Result<String, String>;
}

pub struct SystemLaunchctl;

impl Launchctl for SystemLaunchctl {
    fn run(&self, args: &[&str]) -> Result<String, String> {
        let out = std::process::Command::new("/bin/launchctl")
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned()
            + &String::from_utf8_lossy(&out.stderr);
        if out.status.success() {
            Ok(text)
        } else {
            Err(text)
        }
    }
}

/// Install (or replace) the agent: write the definition, then load it into the user's login domain.
pub fn install(
    ctl: &dyn Launchctl,
    home: &Path,
    uid: u32,
    svc: &Service,
) -> Result<PathBuf, JarvisError> {
    svc.validate()?;
    let path = agent_path(home, &svc.label);
    let domain = format!("gui/{uid}");
    // A running older version is unloaded first so the new definition takes effect.
    let _ = ctl.run(&["bootout", &format!("{domain}/{}", svc.label)]);
    std::fs::create_dir_all(path.parent().unwrap_or(home))
        .map_err(|_| bad("cannot create the LaunchAgents directory"))?;
    std::fs::create_dir_all(&svc.log_dir).map_err(|_| bad("cannot create the log directory"))?;
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let _ = std::fs::remove_file(&path);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut f| f.write_all(svc.plist().as_bytes()))
            .map_err(|_| bad("cannot write the agent definition"))?;
    }
    ctl.run(&["bootstrap", &domain, &path.to_string_lossy()])
        .map_err(|e| {
            JarvisError::new(
                ErrorCode::CapabilityUnavailable,
                format!("launchctl refused the agent: {}", e.trim()),
            )
        })?;
    Ok(path)
}

/// Unload and remove the agent. Returns whether anything was installed. Asking twice is fine.
pub fn uninstall(
    ctl: &dyn Launchctl,
    home: &Path,
    uid: u32,
    label: &str,
) -> Result<bool, JarvisError> {
    Service {
        label: label.into(),
        program: "/x".into(),
        args: vec![],
        log_dir: "/x".into(),
    }
    .validate()?;
    let path = agent_path(home, label);
    let loaded = ctl.run(&["bootout", &format!("gui/{uid}/{label}")]).is_ok();
    let existed = path.exists();
    if existed {
        std::fs::remove_file(&path).map_err(|_| bad("cannot remove the agent definition"))?;
    }
    Ok(loaded || existed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub loaded: bool,
    pub state: Option<String>,
    pub pid: Option<u32>,
}

/// Read `launchctl print gui/<uid>/<label>`: loaded or not, its state and process id.
pub fn status(ctl: &dyn Launchctl, uid: u32, label: &str) -> Status {
    match ctl.run(&["print", &format!("gui/{uid}/{label}")]) {
        Err(_) => Status {
            loaded: false,
            state: None,
            pid: None,
        },
        Ok(t) => parse_status(&t),
    }
}

pub fn parse_status(text: &str) -> Status {
    let field = |k: &str| {
        text.lines().find_map(|l| {
            l.trim()
                .strip_prefix(k)
                .and_then(|r| r.trim_start().strip_prefix("= "))
                .map(|v| v.trim().to_string())
        })
    };
    Status {
        loaded: true,
        state: field("state"),
        pid: field("pid").and_then(|p| p.parse().ok()),
    }
}

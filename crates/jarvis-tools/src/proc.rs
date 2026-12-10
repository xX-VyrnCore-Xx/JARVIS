//! The rules of `shell.run` (ADR-036): what a request may look like, what is refused outright, which
//! programs and folders are allowed, and how the owner is told what will happen. Nothing here starts a
//! process; execution is in `jarvis-winsandbox`. These checks run on every platform.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DEFAULT_TIMEOUT_S: u64 = 30;
pub const MAX_TIMEOUT_S: u64 = 120;
const MAX_ARGS: usize = 64;
/// The approval target (the request as JSON) must fit the approvals limit with room to spare.
pub const MAX_TARGET: usize = 1024;
const SCAN_DEPTH: usize = 8;
const SCAN_ENTRIES: usize = 5_000;

/// A request as the owner (later the model) writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    pub timeout_s: u64,
    pub write: bool,
}

/// A request that passed every check, with the real paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub timeout: Duration,
    pub write: bool,
}

/// Where programs may come from besides the owner's folders.
#[derive(Debug, Clone)]
pub struct ProcEnv {
    /// The folder a bare program name is looked up in (`System32`).
    pub system_dir: PathBuf,
    /// Folders whose programs may run: Windows, Program Files.
    pub program_dirs: Vec<PathBuf>,
    /// Windows: a bare name gets `.exe`. Elsewhere a bare name is looked up as it is.
    pub exe_suffix: bool,
    /// May a program inside the owner's working folder run? Yes on Windows (it runs in the container).
    /// No on macOS (ADR-042: a program copied into the sandbox cannot be executed).
    pub owner_programs: bool,
}

impl ProcEnv {
    #[cfg(windows)]
    pub fn from_os() -> ProcEnv {
        let var = |k: &str, d: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| d.into()));
        let root = var("SystemRoot", r"C:\Windows");
        ProcEnv {
            system_dir: root.join("System32"),
            program_dirs: vec![
                root,
                var("ProgramFiles", r"C:\Program Files"),
                var("ProgramFiles(x86)", r"C:\Program Files (x86)"),
            ],
            exe_suffix: true,
            owner_programs: true,
        }
    }

    /// macOS and Linux: only the system program folders (ADR-042). A program of the owner's cannot run
    /// there (the sandbox does not let a copied program execute), so no owner folder is a program folder.
    #[cfg(not(windows))]
    pub fn from_os() -> ProcEnv {
        ProcEnv {
            system_dir: PathBuf::from("/usr/bin"),
            program_dirs: ["/bin", "/usr/bin", "/sbin", "/usr/sbin"]
                .iter()
                .map(PathBuf::from)
                .collect(),
            exe_suffix: false,
            owner_programs: false,
        }
    }
}

/// Read a request from JSON. `program` and `cwd` are required, `args` is a list of strings.
pub fn parse(v: &Value) -> Result<Request, &'static str> {
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let program = text("program").ok_or("a program is required")?;
    let cwd = text("cwd").ok_or("a working folder is required")?;
    if program.is_empty() || program.len() > 260 || cwd.is_empty() || cwd.len() > 260 {
        return Err("the program or folder is empty or too long");
    }
    let args = match v.get("args") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| x.as_str().map(str::to_string).ok_or("arguments are text"))
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err("arguments are a list of text"),
    };
    if args.len() > MAX_ARGS {
        return Err("too many arguments");
    }
    let timeout_s = match v.get("timeout_s") {
        None | Some(Value::Null) => DEFAULT_TIMEOUT_S,
        Some(t) => t.as_u64().ok_or("the timeout is a number of seconds")?,
    };
    if timeout_s == 0 || timeout_s > MAX_TIMEOUT_S {
        return Err("the timeout is 1 to 120 seconds");
    }
    let write = match v.get("write") {
        None | Some(Value::Null) => false,
        Some(w) => w.as_bool().ok_or("write is true or false")?,
    };
    let any_bad = |s: &str| s.contains('\0');
    if any_bad(program) || any_bad(cwd) || args.iter().any(|a| any_bad(a)) {
        return Err("text with a NUL character is not allowed");
    }
    let r = Request {
        program: program.into(),
        args,
        cwd: cwd.into(),
        timeout_s,
        write,
    };
    if target_json(&r).len() > MAX_TARGET {
        return Err("the request is too long to be approved in one piece");
    }
    Ok(r)
}

/// The request as the approval target: exactly what is shown and bound by hash.
pub fn target_json(r: &Request) -> String {
    json!({
        "program": r.program,
        "args": r.args,
        "cwd": r.cwd,
        "timeout_s": r.timeout_s,
        "write": r.write,
    })
    .to_string()
}

/// What the owner reads before deciding. Nothing is summarised.
pub fn describe(c: &Checked) -> String {
    let args: Vec<String> = c.args.iter().map(|a| format!("[{a}]")).collect();
    format!(
        "Run {} with {} in {}. {}. Network off. Stops after {} s.",
        c.program.display(),
        if args.is_empty() {
            "no arguments".to_string()
        } else {
            format!("arguments {}", args.join(" "))
        },
        c.cwd.display(),
        if c.write {
            "May read and write in that folder"
        } else {
            "May read that folder, not change it"
        },
        c.timeout.as_secs()
    )
}

const BANNED_PROGRAMS: [&str; 12] = [
    "format", "diskpart", "bcdedit", "vssadmin", "schtasks", "sc", "takeown", "icacls", "runas",
    "cacls", "wmic", "mshta",
];
/// Refused on macOS and Linux (ADR-042): privilege, accounts, disks, services, the system's own settings
/// and the way into the keychain. The sandbox is the wall; this list only narrows further.
const BANNED_UNIX: [&str; 26] = [
    "sudo",
    "su",
    "doas",
    "diskutil",
    "launchctl",
    "osascript",
    "security",
    "dd",
    "csrutil",
    "tccutil",
    "mkfs",
    "passwd",
    "dscl",
    "sysadminctl",
    "systemsetup",
    "pmset",
    "nvram",
    "hdiutil",
    "kextload",
    "spctl",
    "mount",
    "umount",
    "shutdown",
    "reboot",
    "halt",
    "crontab",
];
/// Whole words that are refused (short ones must not match inside other words).
const BANNED_WORDS: [&str; 3] = ["iex", "invoke-expression", "-encodedcommand"];
/// Pieces that are refused wherever they appear in a word.
const BANNED_PHRASES: [&str; 3] = ["downloadstring", "downloadfile", "frombase64string"];

fn base_name(program: &str) -> String {
    let n = program.rsplit(['\\', '/']).next().unwrap_or(program);
    let n = n.to_lowercase();
    n.strip_suffix(".exe").map(str::to_string).unwrap_or(n)
}

/// Why the command is refused without asking, or `None`. Defence in depth: the container is the wall.
pub fn refusal(program: &str, args: &[String]) -> Option<&'static str> {
    let own = base_name(program);
    if BANNED_PROGRAMS.contains(&own.as_str()) || BANNED_UNIX.contains(&own.as_str()) {
        return Some("that program is on the refused list");
    }
    let joined = args.join(" ").to_lowercase();
    // The program itself first, then every word of the arguments: a shell can run any of them.
    let mut words: Vec<&str> = vec![own.as_str()];
    words.extend(
        joined
            .split(|c: char| c.is_whitespace() || ";&|()<>,'\"`".contains(c))
            .filter(|t| !t.is_empty()),
    );
    let powershell = words
        .iter()
        .any(|w| matches!(base_name(w).as_str(), "powershell" | "pwsh"));
    for (i, t) in words.iter().enumerate() {
        let name = base_name(t);
        if BANNED_PROGRAMS.contains(&name.as_str()) || BANNED_UNIX.contains(&name.as_str()) {
            return Some("a refused program is named in the command");
        }
        if BANNED_WORDS.contains(t) || BANNED_PHRASES.iter().any(|p| t.contains(p)) {
            return Some("that expression is on the refused list");
        }
        // `-enc`, `-ec`, `-EncodedCommand` and every abbreviation PowerShell accepts.
        let abbrev = t.len() >= 3 && "-encodedcommand".starts_with(t);
        if abbrev || (powershell && matches!(*t, "-e" | "-ec")) {
            return Some("an encoded command is refused");
        }
        let next = words.get(i + 1).copied().unwrap_or("");
        if name == "net" && matches!(next, "user" | "users" | "localgroup" | "accounts") {
            return Some("changing accounts is refused");
        }
        if name == "reg"
            && matches!(
                next,
                "add" | "delete" | "import" | "load" | "unload" | "restore" | "copy" | "save"
            )
        {
            return Some("writing the registry is refused");
        }
        if name == "cipher" && words[i + 1..].iter().any(|x| x.starts_with("/w")) {
            return Some("wiping free space is refused");
        }
    }
    None
}

fn path_of(raw: &str) -> Result<PathBuf, &'static str> {
    let n = jarvis_security::policy::normalize(raw).ok_or("the path is not allowed")?;
    Ok(jarvis_security::policy::os_path(&n))
}

fn canon_all(dirs: &[PathBuf]) -> Vec<PathBuf> {
    dirs.iter()
        .filter_map(|d| std::fs::canonicalize(d).ok())
        .collect()
}

/// Find the program: an absolute path, or a bare name in the system folder (`.exe` is added when the
/// name has no extension). It must exist, be a file, and lie in a program folder or an owner folder.
fn resolve_program(roots: &[PathBuf], env: &ProcEnv, raw: &str) -> Result<PathBuf, &'static str> {
    let bare = !raw.contains(['\\', '/', ':']);
    let candidate = if bare && env.exe_suffix {
        let mut n = raw.to_string();
        if !n.contains('.') {
            n.push_str(".exe");
        }
        env.system_dir.join(n)
    } else if bare {
        // A bare name is looked up in the system folders in order.
        env.program_dirs
            .iter()
            .map(|d| d.join(raw))
            .find(|p| p.exists())
            .unwrap_or_else(|| env.system_dir.join(raw))
    } else {
        let p = path_of(raw)?;
        if !p.is_absolute() {
            return Err("the program path must be absolute");
        }
        p
    };
    let real = std::fs::canonicalize(&candidate).map_err(|_| "the program was not found")?;
    if !std::fs::metadata(&real).is_ok_and(|m| m.is_file()) {
        return Err("the program is not a file");
    }
    let allowed = canon_all(&env.program_dirs)
        .into_iter()
        .chain(canon_all(roots))
        .any(|d| real.starts_with(&d));
    if !allowed {
        return Err("the program is outside the folders programs may run from");
    }
    Ok(real)
}

/// The working folder: a real folder inside an owner folder, with nothing locked below it and small
/// enough to look through. Anything else is refused (ADR-036: a command must not read what `fs.read`
/// would refuse).
fn resolve_cwd(roots: &[PathBuf], raw: &str) -> Result<PathBuf, &'static str> {
    let real = std::fs::canonicalize(path_of(raw)?).map_err(|_| "the folder does not exist")?;
    if !std::fs::metadata(&real).is_ok_and(|m| m.is_dir()) {
        return Err("the working folder is not a folder");
    }
    let rel = roots
        .iter()
        .find_map(|r| real.strip_prefix(r).ok())
        .ok_or("the folder is outside the allowed folders")?;
    if crate::files::is_locked(rel) {
        return Err("the folder is locked");
    }
    scan_tree(&real)?;
    Ok(real)
}

/// Refuse when a locked name is anywhere below `dir`, or the tree is too deep or too big to be sure.
pub fn scan_tree(dir: &Path) -> Result<(), &'static str> {
    let mut seen = 0usize;
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    while let Some((d, depth)) = stack.pop() {
        let rd = std::fs::read_dir(&d).map_err(|_| "the folder could not be looked through")?;
        for e in rd {
            let e = e.map_err(|_| "the folder could not be looked through")?;
            seen += 1;
            if seen > SCAN_ENTRIES {
                return Err("the folder is too big to check for secrets");
            }
            if crate::files::is_locked_name(&e.file_name().to_string_lossy()) {
                return Err("the folder holds a locked file");
            }
            let t = e
                .file_type()
                .map_err(|_| "the folder could not be looked through")?;
            if t.is_dir() {
                if depth + 1 > SCAN_DEPTH {
                    return Err("the folder is too deep to check for secrets");
                }
                stack.push((e.path(), depth + 1));
            }
        }
    }
    Ok(())
}

/// Every check, in order. Changes nothing and starts nothing.
pub fn check(roots: &[PathBuf], env: &ProcEnv, r: &Request) -> Result<Checked, &'static str> {
    if let Some(why) = refusal(&r.program, &r.args) {
        return Err(why);
    }
    let program = resolve_program(roots, env, &r.program)?;
    if let Some(why) = refusal(&program.to_string_lossy(), &r.args) {
        return Err(why);
    }
    let cwd = resolve_cwd(roots, &r.cwd)?;
    // A program from an owner folder must lie in the working folder: that is the only owner folder the
    // container can read, and it has just been checked for secrets.
    let in_system = canon_all(&env.program_dirs)
        .iter()
        .any(|d| program.starts_with(d));
    if !in_system && !program.starts_with(&cwd) {
        return Err("a program of your own must be inside the working folder");
    }
    if !env.owner_programs && !in_system {
        return Err(
            "only system programs run here; run a script with a system interpreter, for example /bin/sh script.sh",
        );
    }
    Ok(Checked {
        program,
        args: r.args.clone(),
        cwd,
        timeout: Duration::from_secs(r.timeout_s),
        write: r.write,
    })
}

/// The only environment a worker gets (ADR-036): system variables and its own private `TEMP`.
/// Nothing from the core's environment (API keys, tokens, user paths) is copied.
pub fn minimal_env(env: &ProcEnv, temp: &Path) -> Vec<(String, String)> {
    let root = env
        .system_dir
        .parent()
        .map_or_else(String::new, |p| p.to_string_lossy().into_owned());
    let sys = env.system_dir.to_string_lossy().into_owned();
    let t = temp.to_string_lossy().into_owned();
    vec![
        ("SystemRoot".into(), root.clone()),
        ("SystemDrive".into(), root.chars().take(2).collect()),
        ("ComSpec".into(), format!("{sys}\\cmd.exe")),
        ("PATH".into(), format!("{sys};{root}")),
        ("PATHEXT".into(), ".COM;.EXE;.BAT;.CMD".into()),
        // Starting an AppContainer process looks for these; they point at the private folder, never
        // at the owner's real profile.
        ("LOCALAPPDATA".into(), t.clone()),
        ("APPDATA".into(), t.clone()),
        ("USERPROFILE".into(), t.clone()),
        ("TEMP".into(), t.clone()),
        ("TMP".into(), t),
    ]
}

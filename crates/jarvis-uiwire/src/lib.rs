//! Looking at other programs' windows through Windows UI Automation (ADR-039, slice 8a). A small crate with
//! no unsafe code and nothing from the rest of JARVIS, so the Windows helper can use it too. Only the
//! policy lives here: which programs are never looked at, how a window's element tree becomes a short
//! text outline, what is hidden (password fields, off-screen and empty elements) and how big the result
//! may be. The real UI Automation sits behind the `Ui` trait in a separate Windows helper; every test
//! here uses a fake. Nothing the helper says is trusted: it is filtered again here.

pub const MAX_ELEMENTS: usize = 300;
pub const MAX_OUTLINE: usize = 20 * 1024;
pub const MAX_WINDOWS: usize = 50;
const MAX_TEXT: usize = 200;
const MAX_NAME: usize = 120;
const MAX_DEPTH: u8 = 8;

/// A visible top-level window. `id` is the helper's handle in text form; the model only ever uses one
/// the core listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub id: String,
    pub title: String,
    /// The program's file name without the extension, lowercase (`notepad`).
    pub program: String,
    pub pid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Element {
    /// Short id made by the helper, like `e12`: the only way to name an element for an action.
    pub id: String,
    /// `button`, `edit`, `text`, `menu item`, ...
    pub control: String,
    pub name: String,
    /// The text of an ordinary text box.
    pub text: Option<String>,
    pub enabled: bool,
    pub focused: bool,
    pub offscreen: bool,
    pub password: bool,
    pub empty: bool,
    pub depth: u8,
}

/// What the helper offers. The production one talks to `jarvis-uia`; tests use a fake.
pub trait Ui: Send + Sync {
    fn windows(&self) -> Result<Vec<Window>, String>;
    fn tree(&self, window: &str) -> Result<Vec<Element>, String>;
}

/// Programs that are never listed, looked at or acted on: password managers, credential and security
/// windows, remote-control clients, and JARVIS itself. The owner can add more, never remove these.
pub const DENIED_PROGRAMS: &[&str] = &[
    "keepass",
    "keepassxc",
    "1password",
    "bitwarden",
    "lastpass",
    "dashlane",
    "enpass",
    "nordpass",
    "roboform",
    "keeper",
    "credentialuibroker",
    "consent",
    "logonui",
    "winlogon",
    "secureboot",
    "securityhealthui",
    "securityhealthsystray",
    "windowsdefender",
    "mstsc",
    "msra",
    "quickassist",
    "anydesk",
    "teamviewer",
    "rustdesk",
    "jarvis",
    "jarvis-desktop",
    "jarvisd",
];

/// Why a window's program is off limits, or `None` when it may be looked at.
pub fn refusal(w: &Window, self_pid: u32, extra: &[String]) -> Option<&'static str> {
    let p = w.program.to_ascii_lowercase();
    if w.pid == self_pid || p == "jarvis" || p == "jarvis-desktop" || p == "jarvisd" {
        return Some("JARVIS does not look at or act on itself");
    }
    if DENIED_PROGRAMS.contains(&p.as_str()) {
        return Some("that program is on the list of programs JARVIS never looks at");
    }
    if extra.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
        return Some("you put that program on the list of programs JARVIS never looks at");
    }
    None
}

/// The windows the model may be told about: refused programs are not even named.
pub fn visible_windows(all: Vec<Window>, self_pid: u32, extra: &[String]) -> Vec<Window> {
    all.into_iter()
        .filter(|w| refusal(w, self_pid, extra).is_none() && !w.id.is_empty())
        .take(MAX_WINDOWS)
        .collect()
}

fn clean(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = flat.chars().take(max).collect();
    if flat.chars().count() > max {
        out.push('…');
    }
    out.replace('"', "'")
}

fn id_ok(id: &str) -> bool {
    id.len() <= 8
        && id.starts_with('e')
        && id.len() > 1
        && id[1..].bytes().all(|b| b.is_ascii_digit())
}

/// The list of windows as text for the model.
pub fn describe_windows(ws: &[Window]) -> String {
    let mut out = String::new();
    for w in ws {
        out.push_str(&format!(
            "{} {} \"{}\"\n",
            w.id.replace(char::is_whitespace, ""),
            clean(&w.program, 40),
            clean(&w.title, MAX_NAME)
        ));
    }
    if out.is_empty() {
        out.push_str("(no windows)\n");
    }
    out
}

/// Names that say a text box holds a secret even when the program did not flag it as a password field.
const SECRET_WORDS: [&str; 14] = [
    "password",
    "passcode",
    "passphrase",
    "passwort",
    "contraseña",
    "mot de passe",
    "senha",
    "pin",
    "secret",
    "token",
    "cvv",
    "cvc",
    "otp",
    "recovery key",
];

fn secret_name(name: &str) -> bool {
    let n = name.to_lowercase();
    SECRET_WORDS.iter().any(|w| {
        if *w == "pin" || *w == "otp" {
            // Short words only as whole words, so "spinner" or "option" are not hidden.
            n.split(|c: char| !c.is_alphanumeric()).any(|x| x == *w)
        } else {
            n.contains(w)
        }
    })
}

/// A window's elements as a short outline. Password fields show no value; off-screen, hidden and
/// empty-size elements and elements the helper gave a bad id are dropped; size is capped.
pub fn outline(elements: &[Element]) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut cut = false;
    for e in elements {
        if e.offscreen || e.empty || !id_ok(&e.id) {
            continue;
        }
        if n >= MAX_ELEMENTS {
            cut = true;
            break;
        }
        let mut line = format!(
            "{}{} {} \"{}\"",
            "  ".repeat(usize::from(e.depth.min(MAX_DEPTH))),
            e.id,
            clean(&e.control, 24),
            clean(&e.name, MAX_NAME)
        );
        if e.password || (e.text.is_some() && secret_name(&e.name)) {
            line.push_str(" = [password field]");
        } else if let Some(t) = &e.text {
            line.push_str(&format!(" = \"{}\"", clean(t, MAX_TEXT)));
        }
        if !e.enabled {
            line.push_str(" [disabled]");
        }
        if e.focused {
            line.push_str(" [focused]");
        }
        line.push('\n');
        if out.len() + line.len() > MAX_OUTLINE {
            cut = true;
            break;
        }
        out.push_str(&line);
        n += 1;
    }
    if out.is_empty() {
        out.push_str("(nothing readable in this window)\n");
    }
    if cut {
        out.push_str("[outline cut]\n");
    }
    out
}

/// `ui.windows`: the allowed windows, as text.
pub fn windows(ui: &dyn Ui, self_pid: u32, extra: &[String]) -> Result<String, String> {
    let all = ui
        .windows()
        .map_err(|_| "the screen could not be read".to_string())?;
    Ok(describe_windows(&visible_windows(all, self_pid, extra)))
}

/// `ui.look`: one window the core itself listed (never a handle the model made up), as an outline.
pub fn look(ui: &dyn Ui, window: &str, self_pid: u32, extra: &[String]) -> Result<String, String> {
    let all = ui
        .windows()
        .map_err(|_| "the screen could not be read".to_string())?;
    let w = all
        .iter()
        .find(|w| w.id == window)
        .ok_or("no such window: list the windows first")?;
    if let Some(why) = refusal(w, self_pid, extra) {
        return Err(why.into());
    }
    let tree = ui
        .tree(&w.id)
        .map_err(|_| "that window could not be read".to_string())?;
    Ok(format!(
        "Window \"{}\" ({})\n{}",
        clean(&w.title, MAX_NAME),
        clean(&w.program, 40),
        outline(&tree)
    ))
}

// ---- The wire format between the core and the helper (one JSON line each way). The helper is a
// separate program the core does not trust: every answer is decoded with caps and nothing is taken as is.

use serde_json::{json, Value};

const MAX_WIRE_WINDOWS: usize = 200;
const MAX_WIRE_ELEMENTS: usize = 3000;
const MAX_WIRE_STR: usize = 2000;

/// What the core asks the helper for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Windows,
    Tree(String),
}

pub fn encode_request(r: &Request) -> String {
    match r {
        Request::Windows => json!({"op": "windows"}).to_string(),
        Request::Tree(w) => json!({"op": "tree", "window": w}).to_string(),
    }
}

pub fn decode_request(line: &str) -> Result<Request, &'static str> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|_| "not a request")?;
    match v["op"].as_str() {
        Some("windows") => Ok(Request::Windows),
        Some("tree") => {
            let w = v["window"].as_str().ok_or("no window")?;
            if w.is_empty() || w.len() > 20 || !w.bytes().all(|b| b.is_ascii_digit()) {
                return Err("a window handle is a number");
            }
            Ok(Request::Tree(w.into()))
        }
        _ => Err("unknown operation"),
    }
}

pub fn encode_windows(ws: &[Window]) -> String {
    let list: Vec<Value> = ws
        .iter()
        .map(|w| json!({"id": w.id, "title": w.title, "program": w.program, "pid": w.pid}))
        .collect();
    json!({"ok": true, "windows": list}).to_string()
}

pub fn encode_elements(es: &[Element]) -> String {
    let list: Vec<Value> = es
        .iter()
        .map(|e| {
            json!({"id": e.id, "control": e.control, "name": e.name, "text": e.text,
                "enabled": e.enabled, "focused": e.focused, "offscreen": e.offscreen,
                "password": e.password, "empty": e.empty, "depth": e.depth})
        })
        .collect();
    json!({"ok": true, "elements": list}).to_string()
}

pub fn encode_error(why: &str) -> String {
    json!({"ok": false, "error": clean(why, 120)}).to_string()
}

fn field(v: &Value, k: &str) -> String {
    v[k].as_str()
        .unwrap_or_default()
        .chars()
        .take(MAX_WIRE_STR)
        .collect()
}

fn answer(line: &str, key: &str) -> Result<Vec<Value>, String> {
    let v: Value = serde_json::from_str(line.trim())
        .map_err(|_| "the helper's answer is not readable".to_string())?;
    if v["ok"] != json!(true) {
        return Err("the helper could not do that".into());
    }
    v[key]
        .as_array()
        .cloned()
        .ok_or_else(|| "the helper's answer is incomplete".to_string())
}

pub fn decode_windows(line: &str) -> Result<Vec<Window>, String> {
    Ok(answer(line, "windows")?
        .iter()
        .take(MAX_WIRE_WINDOWS)
        .map(|w| Window {
            id: field(w, "id"),
            title: field(w, "title"),
            program: field(w, "program"),
            pid: w["pid"]
                .as_u64()
                .and_then(|p| u32::try_from(p).ok())
                .unwrap_or(0),
        })
        .collect())
}

pub fn decode_elements(line: &str) -> Result<Vec<Element>, String> {
    Ok(answer(line, "elements")?
        .iter()
        .take(MAX_WIRE_ELEMENTS)
        .map(|e| Element {
            id: field(e, "id"),
            control: field(e, "control"),
            name: field(e, "name"),
            text: e["text"]
                .as_str()
                .map(|t| t.chars().take(MAX_WIRE_STR).collect()),
            enabled: e["enabled"].as_bool().unwrap_or(false),
            focused: e["focused"].as_bool().unwrap_or(false),
            offscreen: e["offscreen"].as_bool().unwrap_or(true),
            // A missing flag means "treat as a password field": the safe reading.
            password: e["password"].as_bool().unwrap_or(true),
            empty: e["empty"].as_bool().unwrap_or(true),
            depth: e["depth"]
                .as_u64()
                .map_or(0, |d| d.min(u64::from(MAX_DEPTH)) as u8),
        })
        .collect())
}

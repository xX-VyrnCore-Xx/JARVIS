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
    /// How long ago the owner last touched the keyboard or mouse, in milliseconds; `None` when the
    /// provider cannot tell (then nothing waits). Actions pause while this is under two seconds.
    fn owner_idle_ms(&self) -> Option<u64> {
        None
    }
    /// Show a coloured frame around the window until the returned guard is dropped (slice 9-2). It only
    /// shows where JARVIS is working: the default shows nothing, and a failure to show it never stops or
    /// allows anything.
    fn frame(&self, _window: &str) -> Option<Box<dyn Send>> {
        None
    }
    /// Do one already-checked action (slice 8b). The default does nothing and says so: a provider that
    /// cannot act (the read-only ones, the fakes of 8a) can never be used to act by mistake.
    /// `expect` is the control the plan was made for: the helper must find that same control (type and
    /// name) under the element id, or do nothing.
    fn act(
        &self,
        _window: &str,
        _action: &Action,
        _expect: Option<&Element>,
    ) -> Result<(), String> {
        Err("this provider cannot act".into())
    }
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

// ---- Acting (slice 8b-1). Everything here is decided by the core before anything reaches Windows; the
// helper only does what the core already allowed, and refuses what it would refuse itself.

pub const MAX_TYPED: usize = 2000;
/// How much of the typed text the approval summary can show; the real length is always told.
const SUMMARY_TEXT: usize = 120;
const MAX_SUMMARY: usize = 300;

/// The only keys and chords `ui.key` can send. Alt+F4, Win keys, Ctrl+W and the rest are not here.
pub const KEYS: [&str; 13] = [
    "Enter", "Tab", "Esc", "Up", "Down", "Left", "Right", "Ctrl+C", "Ctrl+V", "Ctrl+X", "Ctrl+A",
    "Ctrl+Z", "Ctrl+S",
];

/// Controls that `ui.invoke` can press (UIA Invoke, Toggle and Select).
const PRESSABLE: [&str; 9] = [
    "button",
    "link",
    "menu item",
    "tab item",
    "checkbox",
    "radio button",
    "list item",
    "split button",
    "tree item",
];

/// May `ui.invoke` press this control? The core and the Windows helper both ask this.
pub fn can_press(e: &Element) -> bool {
    PRESSABLE.contains(&e.control.as_str()) && e.enabled && !e.offscreen && !e.empty
}

/// May `ui.type` write into this control? Only an enabled, visible, ordinary text box: never a password
/// field and never one named like a secret. The core and the Windows helper both ask this.
pub fn can_type(e: &Element) -> bool {
    e.control == "edit"
        && e.enabled
        && !e.offscreen
        && !e.empty
        && !e.password
        && !secret_name(&e.name)
}

/// Words that make a control look destructive or costly: marked in the approval, never refused.
const DESTRUCTIVE: [&str; 11] = [
    "delete",
    "erase",
    "format",
    "uninstall",
    "pay",
    "buy",
    "purchase",
    "send money",
    "transfer",
    "confirm purchase",
    "remove",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Invoke { element: String },
    Type { element: String, text: String },
    Key { keys: String },
}

/// The key list spelling of a key the model wrote in any letter case, or `None` when it is not allowed.
pub fn canonical_keys(keys: &str) -> Option<&'static str> {
    KEYS.iter()
        .find(|k| k.eq_ignore_ascii_case(keys.trim()))
        .copied()
}

fn text_ok(text: &str) -> Result<(), &'static str> {
    if text.is_empty() {
        return Err("there is no text to type");
    }
    if text.chars().count() > MAX_TYPED {
        return Err("that text is too long to type");
    }
    if text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err("that text has control characters");
    }
    Ok(())
}

fn destructive(name: &str) -> bool {
    let words: Vec<String> = name
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect();
    let joined = format!(" {} ", words.join(" "));
    DESTRUCTIVE
        .iter()
        .any(|d| joined.contains(&format!(" {d} ")))
}

/// What the owner is asked to approve, and what is checked again just before it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub window: Window,
    pub element: Option<Element>,
    pub action: Action,
    /// Plain words for the approval card, at most 300 characters.
    pub summary: String,
    pub destructive: bool,
}

fn listed_window(ui: &dyn Ui, id: &str, self_pid: u32, extra: &[String]) -> Result<Window, String> {
    if !window_ok(id) {
        return Err("no such window: list the windows first".into());
    }
    let all = ui
        .windows()
        .map_err(|_| "the screen could not be read".to_string())?;
    let w = all
        .into_iter()
        .find(|w| w.id == id)
        .ok_or("no such window: list the windows first")?;
    if let Some(why) = refusal(&w, self_pid, extra) {
        return Err(why.into());
    }
    Ok(w)
}

fn find_element(ui: &dyn Ui, window: &str, id: &str) -> Result<Element, String> {
    if !id_ok(id) {
        return Err("no such control: look at the window first".into());
    }
    let tree = ui
        .tree(window)
        .map_err(|_| "that window could not be read".to_string())?;
    tree.into_iter()
        .find(|e| e.id == id && !e.offscreen && !e.empty)
        .ok_or_else(|| "no such control: look at the window first".to_string())
}

fn first(s: &str, n: usize) -> String {
    clean(s, n)
}

/// Check an action against the policy and describe it. Does nothing to the window.
pub fn plan_action(
    ui: &dyn Ui,
    window: &str,
    action: &Action,
    self_pid: u32,
    extra: &[String],
) -> Result<Plan, String> {
    let w = listed_window(ui, window, self_pid, extra)?;
    let who = format!("{} \"{}\"", first(&w.program, 40), first(&w.title, 60));
    let (element, summary, danger) = match action {
        Action::Invoke { element } => {
            let e = find_element(ui, &w.id, element)?;
            if !can_press(&e) {
                return Err("that control cannot be pressed".into());
            }
            let danger = destructive(&e.name);
            let mut s = format!("Press {} \"{}\" in {}.", e.control, first(&e.name, 80), who);
            if danger {
                s.push_str(" WARNING: this looks destructive or costs money.");
            }
            (Some(e), s, danger)
        }
        Action::Type { element, text } => {
            text_ok(text).map_err(String::from)?;
            let e = find_element(ui, &w.id, element)?;
            if !can_type(&e) {
                return Err("that is not an ordinary text box".into());
            }
            let n = text.chars().count();
            let s = format!(
                "Type {n} characters into the text box \"{}\" in {}: \"{}\"",
                first(&e.name, 60),
                who,
                first(text, SUMMARY_TEXT)
            );
            (Some(e), s, false)
        }
        Action::Key { keys } => {
            let k = canonical_keys(keys).ok_or("that key is not on the list")?;
            (None, format!("Send the key {k} to {who}."), false)
        }
    };
    let action = match action {
        Action::Key { keys } => Action::Key {
            keys: canonical_keys(keys).unwrap_or_default().into(),
        },
        a => a.clone(),
    };
    Ok(Plan {
        window: w,
        element,
        action,
        summary: summary.chars().take(MAX_SUMMARY).collect(),
        destructive: danger,
    })
}

/// Run an approved plan: the plan is made again from what is on the screen now, and it only runs when
/// it is the same one the owner saw (same program, process, window title and control).
pub fn perform(ui: &dyn Ui, plan: &Plan, self_pid: u32, extra: &[String]) -> Result<(), String> {
    let now = plan_action(ui, &plan.window.id, &plan.action, self_pid, extra)?;
    let same_control = match (&now.element, &plan.element) {
        (Some(a), Some(b)) => a.id == b.id && a.control == b.control && a.name == b.name,
        (None, None) => true,
        _ => false,
    };
    if now.window != plan.window || now.action != plan.action || !same_control {
        return Err("the window changed since it was approved".into());
    }
    ui.act(&plan.window.id, &plan.action, plan.element.as_ref())
        .map_err(|_| "the action could not be done".to_string())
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
    /// How long the owner has been idle.
    Idle,
    Tree(String),
    /// `control` and `name` are what the core saw at the element id (empty for a key): the helper
    /// refuses when the element now there is a different one.
    Act {
        window: String,
        action: Action,
        control: String,
        name: String,
    },
    /// Draw a coloured frame around the window for `ms` milliseconds (at most `MAX_FRAME_MS`), then
    /// exit. It only shows where JARVIS is working: it takes no focus, no input and changes nothing.
    Frame {
        window: String,
        ms: u64,
    },
}

/// The longest a frame stays on its own; the core stops it earlier when the action is over.
pub const MAX_FRAME_MS: u64 = 60_000;

pub fn encode_request(r: &Request) -> String {
    match r {
        Request::Windows => json!({"op": "windows"}).to_string(),
        Request::Idle => json!({"op": "idle"}).to_string(),
        Request::Tree(w) => json!({"op": "tree", "window": w}).to_string(),
        Request::Frame { window, ms } => {
            json!({"op": "frame", "window": window, "ms": ms}).to_string()
        }
        Request::Act {
            window,
            action,
            control,
            name,
        } => match action {
            Action::Invoke { element } => {
                json!({"op": "act", "window": window, "kind": "invoke", "element": element,
                    "control": control, "name": name})
            }
            Action::Type { element, text } => {
                json!({"op": "act", "window": window, "kind": "type", "element": element, "text": text,
                    "control": control, "name": name})
            }
            Action::Key { keys } => {
                json!({"op": "act", "window": window, "kind": "key", "keys": keys})
            }
        }
        .to_string(),
    }
}

pub fn decode_request(line: &str) -> Result<Request, &'static str> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|_| "not a request")?;
    match v["op"].as_str() {
        Some("windows") => Ok(Request::Windows),
        Some("idle") => Ok(Request::Idle),
        Some("tree") => {
            let w = v["window"].as_str().ok_or("no window")?;
            if !window_ok(w) {
                return Err("a window handle is a number");
            }
            Ok(Request::Tree(w.into()))
        }
        Some("frame") => {
            let w = v["window"].as_str().ok_or("no window")?;
            if !window_ok(w) {
                return Err("a window handle is a number");
            }
            let ms = v["ms"].as_u64().ok_or("no duration")?;
            if ms == 0 || ms > MAX_FRAME_MS {
                return Err("a frame lasts between 1 ms and a minute");
            }
            Ok(Request::Frame {
                window: w.into(),
                ms,
            })
        }
        Some("act") => {
            let w = v["window"].as_str().ok_or("no window")?;
            if !window_ok(w) {
                return Err("a window handle is a number");
            }
            let element = || -> Result<String, &'static str> {
                let e = v["element"].as_str().ok_or("no element")?;
                if id_ok(e) {
                    Ok(e.into())
                } else {
                    Err("not an element id")
                }
            };
            let (control, name) = (
                v["control"].as_str().unwrap_or_default(),
                v["name"].as_str().unwrap_or_default(),
            );
            let needs_control = matches!(v["kind"].as_str(), Some("invoke" | "type"));
            if needs_control && (control.is_empty() || control.len() > 24) {
                return Err("the control the action was planned for is missing");
            }
            if name.chars().count() > MAX_WIRE_STR {
                return Err("that control name is too long");
            }
            let action = match v["kind"].as_str() {
                Some("invoke") => Action::Invoke {
                    element: element()?,
                },
                Some("type") => {
                    let text = v["text"].as_str().ok_or("no text")?;
                    text_ok(text)?;
                    Action::Type {
                        element: element()?,
                        text: text.into(),
                    }
                }
                Some("key") => Action::Key {
                    keys: canonical_keys(v["keys"].as_str().ok_or("no keys")?)
                        .ok_or("that key is not on the list")?
                        .into(),
                },
                _ => return Err("unknown action"),
            };
            Ok(Request::Act {
                window: w.into(),
                action,
                control: control.into(),
                name: name.into(),
            })
        }
        _ => Err("unknown operation"),
    }
}

fn window_ok(w: &str) -> bool {
    !w.is_empty() && w.len() <= 20 && w.bytes().all(|b| b.is_ascii_digit())
}

pub fn encode_idle(ms: u64) -> String {
    json!({"ok": true, "idle_ms": ms}).to_string()
}

pub fn decode_idle(line: &str) -> Result<u64, String> {
    let v: Value = serde_json::from_str(line.trim())
        .map_err(|_| "the helper's answer is not readable".to_string())?;
    match (v["ok"].as_bool(), v["idle_ms"].as_u64()) {
        (Some(true), Some(ms)) => Ok(ms),
        _ => Err("the helper could not tell".into()),
    }
}

/// The helper's answer to an action: `{"ok":true}` or an error line.
pub fn encode_ack(r: Result<(), &str>) -> String {
    match r {
        Ok(()) => json!({"ok": true}).to_string(),
        Err(why) => encode_error(why),
    }
}

pub fn decode_ack(line: &str) -> Result<(), String> {
    let v: Value = serde_json::from_str(line.trim())
        .map_err(|_| "the helper's answer is not readable".to_string())?;
    if v["ok"] == json!(true) {
        Ok(())
    } else {
        Err("the helper could not do that".into())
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

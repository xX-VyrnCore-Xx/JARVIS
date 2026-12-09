//! Looking at other programs' windows through Windows UI Automation (ADR-039, slice 8a). Only the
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
        if e.password {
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

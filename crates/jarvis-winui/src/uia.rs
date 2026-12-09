//! The Windows side: window enumeration, the UI Automation walk (reading) and the few actions of ADR-039
//! slice 8b (press, type into an ordinary text box, send a key from a fixed list). The core has already
//! decided; everything it asked for is checked again here against what is on screen now.

use jarvis_uiwire::{can_press, can_type, Action, Element, Window};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::{BOOL, BSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_InvokePatternId, UIA_SelectionItemPatternId,
    UIA_TogglePatternId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetLastInputInfo, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_KEYUP, LASTINPUTINFO, VIRTUAL_KEY, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LEFT,
    VK_RETURN, VK_RIGHT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, SetForegroundWindow, GWL_EXSTYLE,
    GW_OWNER, WS_EX_TOOLWINDOW,
};

const MAX_HANDLES: usize = 2000;
const MAX_ELEMENTS: usize = 3000;
const MAX_DEPTH: u8 = 12;
const BUDGET: Duration = Duration::from_secs(8);

/// COM is initialised for the life of one request and released after it.
struct Com;

impl Com {
    fn new() -> Result<Com, String> {
        // SAFETY: plain COM initialisation on this thread, balanced by `CoUninitialize` in `Drop`.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }
            .ok()
            .map_err(|_| "COM could not be started".to_string())?;
        Ok(Com)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: balances the successful `CoInitializeEx` in `Com::new`.
        unsafe { CoUninitialize() };
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    // SAFETY: `lparam` is the address of the `Vec<HWND>` that `top_level` keeps alive for the whole call.
    let v = unsafe { &mut *(lparam.0 as *mut Vec<HWND>) };
    if v.len() < MAX_HANDLES {
        v.push(hwnd);
    }
    BOOL(1)
}

fn program_of(pid: u32) -> String {
    // SAFETY: opening a process for a limited query; the handle is closed below.
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = vec![0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` has `len` writable elements and `h` is a valid process handle.
    let ok = unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();
    // SAFETY: `h` came from `OpenProcess` above and is closed once.
    let _ = unsafe { CloseHandle(h) };
    if !ok {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    let file = path.rsplit(['\\', '/']).next().unwrap_or("");
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    stem.to_ascii_lowercase()
}

/// The visible, un-cloaked, un-owned, titled top-level windows.
pub fn list_windows() -> Result<Vec<Window>, String> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: `collect` only writes into `handles`, which outlives the call.
    unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(std::ptr::addr_of_mut!(handles) as isize),
        )
    }
    .map_err(|_| "the windows could not be listed".to_string())?;
    let mut out = Vec::new();
    for h in handles {
        // SAFETY: each call below only reads window properties of a handle Windows just gave us.
        let (visible, owned, tool, cloaked, len) = unsafe {
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED,
                std::ptr::addr_of_mut!(cloaked).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
            (
                IsWindowVisible(h).as_bool(),
                GetWindow(h, GW_OWNER).is_ok_and(|o| !o.0.is_null()),
                (GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0) != 0,
                cloaked != 0,
                GetWindowTextLengthW(h),
            )
        };
        if !visible || owned || tool || cloaked || len <= 0 {
            continue;
        }
        let mut title = vec![0u16; len as usize + 1];
        // SAFETY: `title` has room for `len + 1` characters.
        let n = unsafe { GetWindowTextW(h, &mut title) };
        let mut pid = 0u32;
        // SAFETY: `pid` is a valid out parameter.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        out.push(Window {
            id: (h.0 as isize).to_string(),
            title: String::from_utf16_lossy(&title[..n.max(0) as usize]),
            program: program_of(pid),
            pid,
        });
    }
    Ok(out)
}

fn control_name(id: i32) -> &'static str {
    match id {
        50000 => "button",
        50002 => "checkbox",
        50003 => "combo box",
        50004 => "edit",
        50005 => "link",
        50006 => "image",
        50007 => "list item",
        50008 => "list",
        50009 => "menu",
        50010 => "menu bar",
        50011 => "menu item",
        50013 => "radio button",
        50015 => "slider",
        50018 => "tab",
        50019 => "tab item",
        50020 => "text",
        50021 => "tool bar",
        50023 => "tree",
        50024 => "tree item",
        50026 => "group",
        50030 => "document",
        50031 => "split button",
        50032 => "window",
        50033 => "pane",
        50037 => "title bar",
        _ => "element",
    }
}

struct Walk {
    out: Vec<Element>,
    /// The live element behind `out[i]`, so an action can use the one the numbering named.
    live: Vec<IUIAutomationElement>,
    start: Instant,
}

fn read_element(e: &IUIAutomationElement, depth: u8, n: usize) -> Element {
    // SAFETY: each property getter only reads from a live UI Automation element.
    unsafe {
        let control = e.CurrentControlType().map_or(0, |c| c.0);
        // An error reading the password flag counts as "this is a password field".
        let password = e.CurrentIsPassword().map_or(true, |b| b.as_bool());
        let empty = e.CurrentBoundingRectangle().map_or(true, |r: RECT| {
            r.right - r.left <= 0 || r.bottom - r.top <= 0
        });
        let text = if !password && matches!(control, 50003 | 50004 | 50030) {
            e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .and_then(|p| p.CurrentValue())
                .ok()
                .map(|b| b.to_string())
        } else {
            None
        };
        Element {
            id: format!("e{n}"),
            control: control_name(control).to_string(),
            name: e.CurrentName().map(|b| b.to_string()).unwrap_or_default(),
            text,
            enabled: e.CurrentIsEnabled().is_ok_and(|b| b.as_bool()),
            focused: e.CurrentHasKeyboardFocus().is_ok_and(|b| b.as_bool()),
            offscreen: e.CurrentIsOffscreen().map_or(true, |b| b.as_bool()),
            password,
            empty,
            depth,
        }
    }
}

fn walk(w: &IUIAutomationTreeWalker, e: &IUIAutomationElement, depth: u8, st: &mut Walk) {
    if st.out.len() >= MAX_ELEMENTS || st.start.elapsed() > BUDGET {
        return;
    }
    let n = st.out.len() + 1;
    st.out.push(read_element(e, depth, n));
    st.live.push(e.clone());
    if depth >= MAX_DEPTH {
        return;
    }
    // SAFETY: tree walking on a live element; a missing child is reported as an error and ends the loop.
    let mut child = unsafe { w.GetFirstChildElement(e) }.ok();
    while let Some(c) = child {
        walk(w, &c, depth + 1, st);
        if st.out.len() >= MAX_ELEMENTS || st.start.elapsed() > BUDGET {
            return;
        }
        // SAFETY: as above.
        child = unsafe { w.GetNextSiblingElement(&c) }.ok();
    }
}

/// COM, the automation object and the walked tree of one window the enumeration still lists.
struct Opened {
    // Declared first, so it is dropped last: every COM object below is released before COM is.
    _com: Com,
    hwnd: HWND,
    pid: u32,
    st: Walk,
}

fn open(window: &str) -> Result<Opened, String> {
    let handle: isize = window
        .parse()
        .map_err(|_| "not a window handle".to_string())?;
    let listed = list_windows()?
        .into_iter()
        .find(|w| w.id == window)
        .ok_or("that window is not open")?;
    let com = Com::new()?;
    // SAFETY: COM is initialised on this thread for the rest of the function.
    let auto: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| "UI Automation is not available".to_string())?;
    let hwnd = HWND(handle as *mut c_void);
    // SAFETY: `hwnd` is a window handle that was just listed.
    let root = unsafe { auto.ElementFromHandle(hwnd) }
        .map_err(|_| "that window cannot be read".to_string())?;
    // SAFETY: plain factory call on a live automation object.
    let walker = unsafe { auto.ControlViewWalker() }
        .map_err(|_| "the window tree cannot be walked".to_string())?;
    let mut st = Walk {
        out: Vec::new(),
        live: Vec::new(),
        start: Instant::now(),
    };
    walk(&walker, &root, 0, &mut st);
    Ok(Opened {
        _com: com,
        hwnd,
        pid: listed.pid,
        st,
    })
}

/// The element tree of one top-level window the enumeration still lists.
pub fn read_tree(window: &str) -> Result<Vec<Element>, String> {
    Ok(open(window)?.st.out)
}

const MAX_NAME_CMP: usize = 2000;

fn same_name(a: &str, b: &str) -> bool {
    a.chars()
        .take(MAX_NAME_CMP)
        .eq(b.chars().take(MAX_NAME_CMP))
}

/// Do one action the core already checked and the owner approved. `control` and `name` are what the
/// core saw at the element id: when something else is there now, nothing is done.
pub fn act(window: &str, action: &Action, control: &str, name: &str) -> Result<(), String> {
    let o = open(window)?;
    match action {
        Action::Key { keys } => send_key(&o, keys),
        Action::Invoke { element } | Action::Type { element, .. } => {
            let i =
                o.st.out
                    .iter()
                    .position(|e| e.id == *element)
                    .ok_or("that control is not there any more")?;
            let (e, live) = (&o.st.out[i], &o.st.live[i]);
            if e.control != control || !same_name(&e.name, name) {
                return Err("the control is not the one that was approved".into());
            }
            match action {
                Action::Invoke { .. } => {
                    if !can_press(e) {
                        return Err("that control cannot be pressed".into());
                    }
                    press(live)
                }
                Action::Type { text, .. } => {
                    if !can_type(e) {
                        return Err("that is not an ordinary text box".into());
                    }
                    // SAFETY: the Value pattern of a live element; `SetValue` only writes its text.
                    let p = unsafe {
                        live.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    }
                    .map_err(|_| "that text box cannot be written to".to_string())?;
                    // SAFETY: as above, with a text the caller capped at 2000 characters.
                    unsafe { p.SetValue(&BSTR::from(text.as_str())) }
                        .map_err(|_| "the text could not be written".to_string())
                }
                Action::Key { .. } => Err("not an element action".into()),
            }
        }
    }
}

/// Press, toggle or select: whichever of the three patterns the control offers, in that order.
fn press(live: &IUIAutomationElement) -> Result<(), String> {
    // SAFETY: each pattern lookup and call below acts on a live element and only presses or selects it.
    unsafe {
        if let Ok(p) = live.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            return p
                .Invoke()
                .map_err(|_| "the control could not be pressed".to_string());
        }
        if let Ok(p) = live.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
            return p
                .Toggle()
                .map_err(|_| "the control could not be toggled".to_string());
        }
        if let Ok(p) = live
            .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
        {
            return p
                .Select()
                .map_err(|_| "the control could not be selected".to_string());
        }
    }
    Err("that control offers no way to be pressed".into())
}

fn key_event(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// Keys of the fixed list (ADR-039) as virtual-key codes: (needs Ctrl, key).
fn key_code(keys: &str) -> Option<(bool, VIRTUAL_KEY)> {
    Some(match keys {
        "Enter" => (false, VK_RETURN),
        "Tab" => (false, VK_TAB),
        "Esc" => (false, VK_ESCAPE),
        "Up" => (false, VK_UP),
        "Down" => (false, VK_DOWN),
        "Left" => (false, VK_LEFT),
        "Right" => (false, VK_RIGHT),
        "Ctrl+C" => (true, VIRTUAL_KEY(0x43)),
        "Ctrl+V" => (true, VIRTUAL_KEY(0x56)),
        "Ctrl+X" => (true, VIRTUAL_KEY(0x58)),
        "Ctrl+A" => (true, VIRTUAL_KEY(0x41)),
        "Ctrl+Z" => (true, VIRTUAL_KEY(0x5A)),
        "Ctrl+S" => (true, VIRTUAL_KEY(0x53)),
        _ => return None,
    })
}

/// Send a key from the fixed list, only when the named window is the one in front: the keys go to whatever
/// is in front, so if it is not the window the owner approved nothing is sent.
fn send_key(o: &Opened, keys: &str) -> Result<(), String> {
    let (ctrl, vk) = key_code(keys).ok_or("that key is not on the list")?;
    // SAFETY: asks Windows to bring a window to the front; it may refuse, which is checked right below.
    let _ = unsafe { SetForegroundWindow(o.hwnd) };
    std::thread::sleep(Duration::from_millis(100));
    // SAFETY: reads which window is in front and who owns it.
    let (front, front_pid) = unsafe {
        let f = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(f, Some(&mut pid));
        (f, pid)
    };
    if front != o.hwnd || front_pid != o.pid {
        return Err("the window is not in front: bring it to the front first".into());
    }
    let mut seq = Vec::new();
    if ctrl {
        seq.push(key_event(VK_CONTROL, false));
    }
    seq.push(key_event(vk, false));
    seq.push(key_event(vk, true));
    if ctrl {
        seq.push(key_event(VK_CONTROL, true));
    }
    // SAFETY: `seq` is a valid slice of keyboard inputs and the size is that of one `INPUT`.
    let sent = unsafe { SendInput(&seq, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == seq.len() {
        Ok(())
    } else {
        Err("the key could not be sent".into())
    }
}

/// How long ago the owner last touched the keyboard or mouse (any program), in milliseconds.
pub fn idle_ms() -> Result<u64, String> {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a valid, correctly sized out structure; the call only reads the system's input clock.
    if !unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        return Err("the idle time could not be read".into());
    }
    // SAFETY: reads the system tick count; no arguments.
    let now = unsafe { GetTickCount() };
    Ok(u64::from(now.wrapping_sub(info.dwTime)))
}

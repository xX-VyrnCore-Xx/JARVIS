//! The Windows side: window enumeration and the UI Automation walk. Reads only.

use jarvis_uiwire::{Element, Window};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_ValuePatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_TOOLWINDOW,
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

/// The element tree of one top-level window the enumeration still lists.
pub fn read_tree(window: &str) -> Result<Vec<Element>, String> {
    let handle: isize = window
        .parse()
        .map_err(|_| "not a window handle".to_string())?;
    if !list_windows()?.iter().any(|w| w.id == window) {
        return Err("that window is not open".into());
    }
    let _com = Com::new()?;
    // SAFETY: COM is initialised on this thread for the rest of the function.
    let auto: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| "UI Automation is not available".to_string())?;
    // SAFETY: `handle` is a window handle that was just listed.
    let root = unsafe { auto.ElementFromHandle(HWND(handle as *mut c_void)) }
        .map_err(|_| "that window cannot be read".to_string())?;
    // SAFETY: plain factory call on a live automation object.
    let walker = unsafe { auto.ControlViewWalker() }
        .map_err(|_| "the window tree cannot be walked".to_string())?;
    let mut st = Walk {
        out: Vec::new(),
        start: Instant::now(),
    };
    walk(&walker, &root, 0, &mut st);
    Ok(st.out)
}

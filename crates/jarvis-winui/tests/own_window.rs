//! The real UI Automation helper against a window this test creates itself (ADR-039, slice 8a): the
//! window is listed, its controls are read, a password field gives no value, a handle that was never
//! listed is refused. Needs an interactive desktop: if the window never shows up the test fails with
//! BLOCKED rather than passing silently.
#![cfg(windows)]

use jarvis_uiwire::{
    decode_ack, decode_elements, decode_windows, encode_request, outline, Action, Element, Request,
};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, FindWindowExW, GetMessageW, PostMessageW,
    PostThreadMessageW, SendMessageW, TranslateMessage, BM_GETCHECK, BS_AUTOCHECKBOX,
    ES_AUTOHSCROLL, ES_PASSWORD, MSG, WINDOW_EX_STYLE, WM_CLOSE, WM_QUIT, WS_CHILD,
    WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

fn helper(line: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-uia"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("start jarvis-uia");
    writeln!(child.stdin.take().unwrap(), "{line}").unwrap();
    let mut out = String::new();
    child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut out)
        .unwrap();
    let _ = child.wait();
    out.lines().next().unwrap_or_default().to_string()
}

struct TestWindow {
    hwnd: isize,
    thread: u32,
    join: Option<std::thread::JoinHandle<()>>,
}

impl TestWindow {
    fn open(title: &str) -> TestWindow {
        let title = title.to_string();
        let (tx, rx) = std::sync::mpsc::channel();
        let join = std::thread::spawn(move || {
            let child =
                |parent: HWND, class: windows::core::PCWSTR, text: &str, style: u32, y: i32| {
                    // SAFETY: creates a child control of a window this thread owns; every argument is plain data.
                    unsafe {
                        CreateWindowExW(
                            WINDOW_EX_STYLE(0),
                            class,
                            &HSTRING::from(text),
                            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                                WS_CHILD.0 | WS_VISIBLE.0 | style,
                            ),
                            10,
                            y,
                            300,
                            30,
                            Some(parent),
                            None,
                            None,
                            None,
                        )
                    }
                    .expect("child control")
                };
            // SAFETY: a top-level window of a built-in class, owned by this thread, which pumps its messages below.
            let parent = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    &HSTRING::from(title.as_str()),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    100,
                    100,
                    500,
                    300,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("top-level window");
            child(
                parent,
                w!("EDIT"),
                "visible-marker-abc",
                ES_AUTOHSCROLL as u32,
                10,
            );
            child(
                parent,
                w!("EDIT"),
                "secret-marker-xyz",
                ES_AUTOHSCROLL as u32 | ES_PASSWORD as u32,
                50,
            );
            child(parent, w!("BUTTON"), "Press-marker", 0, 90);
            child(
                parent,
                w!("BUTTON"),
                "Check-marker",
                BS_AUTOCHECKBOX as u32,
                130,
            );
            // SAFETY: reads this thread's id.
            let tid = unsafe { GetCurrentThreadId() };
            tx.send((parent.0 as isize, tid)).unwrap();
            let mut msg = MSG::default();
            // SAFETY: the standard message loop for the windows this thread created.
            unsafe {
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        });
        let (hwnd, thread) = rx
            .recv_timeout(Duration::from_secs(10))
            .expect("BLOCKED: the test window was not created");
        TestWindow {
            hwnd,
            thread,
            join: Some(join),
        }
    }
}

impl TestWindow {
    /// Is the check box of this window ticked? Asks the control itself, not UI Automation.
    fn checked(&self) -> bool {
        // SAFETY: finds a child of a window this test owns and asks it for its check state.
        unsafe {
            let c = FindWindowExW(
                Some(HWND(self.hwnd as *mut _)),
                None,
                w!("BUTTON"),
                &HSTRING::from("Check-marker"),
            )
            .expect("the check box exists");
            SendMessageW(c, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0))).0 == 1
        }
    }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: asks the window to close and its message loop to end; both ids belong to this test.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.hwnd as *mut _)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[test]
fn the_helper_lists_a_window_reads_its_controls_and_hides_a_password() {
    let marker = format!("JarvisUiaTest-{}", std::process::id());
    let win = TestWindow::open(&marker);
    // The window may take a moment to appear in the desktop's list.
    let t0 = Instant::now();
    let found = loop {
        let ws = decode_windows(&helper(&encode_request(&Request::Windows)))
            .expect("the helper lists windows");
        if let Some(w) = ws.into_iter().find(|w| w.title.contains(&marker)) {
            break w;
        }
        assert!(t0.elapsed() < Duration::from_secs(15), "BLOCKED: the test window never showed up in the desktop's window list (no interactive desktop?)");
        std::thread::sleep(Duration::from_millis(300));
    };
    assert_eq!(found.id, win.hwnd.to_string());
    assert_eq!(found.pid, std::process::id());
    assert!(
        found.program.starts_with("own_window")
            && !found.program.contains('.')
            && found.program == found.program.to_lowercase(),
        "{}",
        found.program
    );

    let els = decode_elements(&helper(&encode_request(&Request::Tree(found.id.clone()))))
        .expect("the helper reads the tree");
    let text = outline(&els);
    assert!(text.contains("visible-marker-abc"), "{text}");
    assert!(text.contains("Press-marker"), "{text}");
    assert!(
        els.iter().any(|e| e.password),
        "a password control was reported as one: {text}"
    );
    assert!(
        !text.contains("secret-marker-xyz"),
        "a password's value must never be read: {text}"
    );

    // A handle that was never listed, and a request that is not one, are refused.
    assert!(decode_elements(&helper(&encode_request(&Request::Tree("1".into())))).is_err());
    let junk = helper("not json");
    assert!(junk.contains("\"ok\":false"), "{junk}");
}

fn tree_of(window: &str) -> Vec<Element> {
    decode_elements(&helper(&encode_request(&Request::Tree(window.into()))))
        .expect("the helper reads the tree")
}

fn act(window: &str, action: Action, e: &Element) -> Result<(), String> {
    decode_ack(&helper(&encode_request(&Request::Act {
        window: window.into(),
        action,
        control: e.control.clone(),
        name: e.name.clone(),
    })))
}

#[test]
fn the_helper_presses_a_control_and_types_into_a_text_box_only_when_what_was_approved_is_still_there(
) {
    let marker = format!("JarvisUiaAct-{}", std::process::id());
    let win = TestWindow::open(&marker);
    let t0 = Instant::now();
    let id = loop {
        let ws = decode_windows(&helper(&encode_request(&Request::Windows)))
            .expect("the helper lists windows");
        if let Some(w) = ws.into_iter().find(|w| w.title.contains(&marker)) {
            break w.id;
        }
        assert!(t0.elapsed() < Duration::from_secs(15), "BLOCKED: the test window never showed up in the desktop's window list (no interactive desktop?)");
        std::thread::sleep(Duration::from_millis(300));
    };
    let els = tree_of(&id);
    let check = els
        .iter()
        .find(|e| e.name == "Check-marker")
        .expect("the check box is in the tree")
        .clone();
    let edit = els
        .iter()
        .find(|e| {
            e.control == "edit" && !e.password && e.text.as_deref() == Some("visible-marker-abc")
        })
        .expect("the ordinary text box is in the tree")
        .clone();
    let pw = els
        .iter()
        .find(|e| e.password)
        .expect("the password box is in the tree")
        .clone();

    // The approved control is not the one under that id any more: nothing happens.
    let mut other = check.clone();
    other.name = "Something else".into();
    assert!(act(
        &id,
        Action::Invoke {
            element: check.id.clone()
        },
        &other
    )
    .is_err());
    assert!(!win.checked(), "a mismatched control must not be pressed");
    // The real one is toggled.
    act(
        &id,
        Action::Invoke {
            element: check.id.clone(),
        },
        &check,
    )
    .expect("the check box is toggled");
    assert!(win.checked(), "the check box is ticked after the press");

    // Text goes into an ordinary text box...
    act(
        &id,
        Action::Type {
            element: edit.id.clone(),
            text: "typed-by-jarvis".into(),
        },
        &edit,
    )
    .expect("the text is written");
    let after = tree_of(&id);
    assert!(
        after
            .iter()
            .any(|e| e.text.as_deref() == Some("typed-by-jarvis")),
        "the text box now holds the typed text: {}",
        outline(&after)
    );
    // ...never into a password field, and never into something that is not a text box.
    assert!(act(
        &id,
        Action::Type {
            element: pw.id.clone(),
            text: "x".into()
        },
        &pw
    )
    .is_err());
    assert!(act(
        &id,
        Action::Type {
            element: check.id.clone(),
            text: "x".into()
        },
        &check
    )
    .is_err());
    // A window that was never listed, or an element that is not there, is refused.
    assert!(act(
        "1",
        Action::Invoke {
            element: check.id.clone()
        },
        &check
    )
    .is_err());
    assert!(act(
        &id,
        Action::Invoke {
            element: "e9999".into()
        },
        &check
    )
    .is_err());
    // A key to a window handle that was never listed is refused (keys to a real window depend on which
    // window is in front, so that part is judged on the owner's PC, not here).
    let k = decode_ack(&helper(&encode_request(&Request::Act {
        window: "1".into(),
        action: Action::Key { keys: "Esc".into() },
        control: String::new(),
        name: String::new(),
    })));
    assert!(k.is_err());
}

/// The four frame bars that exist right now, as (extended style, visible).
fn frame_bars() -> Vec<(u32, bool)> {
    use windows::core::BOOL;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowLongW, IsWindowVisible, GWL_EXSTYLE,
    };
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let mut name = [0u16; 32];
        // SAFETY: `name` is a valid buffer; the call only reads the window's class name.
        let n = unsafe { GetClassNameW(h, &mut name) } as usize;
        if String::from_utf16_lossy(&name[..n]) == "JarvisFrame" {
            // SAFETY: `lp` is the address of the Vec passed by `frame_bars` below, alive for the whole enumeration.
            let out = unsafe { &mut *(lp.0 as *mut Vec<(u32, bool)>) };
            // SAFETY: only reads the window's style and visibility.
            out.push((
                unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32,
                unsafe { IsWindowVisible(h) }.as_bool(),
            ));
        }
        true.into()
    }
    let mut out: Vec<(u32, bool)> = Vec::new();
    // SAFETY: the callback only touches `out`, which outlives the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut out) as isize)) };
    out
}

#[test]
fn the_frame_is_four_click_through_bars_that_disappear_when_the_helper_stops() {
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };
    let win = TestWindow::open("JARVIS frame test");
    let mut child = Command::new(env!("CARGO_BIN_EXE_jarvis-uia"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("start jarvis-uia");
    let line = encode_request(&Request::Frame {
        window: win.hwnd.to_string(),
        ms: 20_000,
    });
    writeln!(child.stdin.take().unwrap(), "{line}").unwrap();
    let until = Instant::now() + Duration::from_secs(15);
    let mut bars = frame_bars();
    while bars.len() < 4 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
        bars = frame_bars();
    }
    assert_eq!(bars.len(), 4, "BLOCKED: the four bars never showed up");
    for (style, visible) in &bars {
        assert!(*visible, "a bar is not visible");
        for need in [WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_EX_NOACTIVATE] {
            assert!(style & need.0 != 0, "a bar lacks style {:#x}", need.0);
        }
    }
    // The core stops the frame by killing the helper; the bars go with it.
    child.kill().unwrap();
    let _ = child.wait();
    let until = Instant::now() + Duration::from_secs(5);
    while !frame_bars().is_empty() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        frame_bars().is_empty(),
        "the bars stayed after the helper stopped"
    );
    // A handle that is not a window draws nothing.
    let bad = helper(&encode_request(&Request::Frame {
        window: "999999999".into(),
        ms: 500,
    }));
    assert!(decode_ack(&bad).is_err());
}

//! The real UI Automation helper against a window this test creates itself (ADR-039, slice 8a): the
//! window is listed, its controls are read, a password field gives no value, a handle that was never
//! listed is refused. Needs an interactive desktop: if the window never shows up the test fails with
//! BLOCKED rather than passing silently.
#![cfg(windows)]

use jarvis_uiwire::{decode_elements, decode_windows, encode_request, outline, Request};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, GetMessageW, PostMessageW, PostThreadMessageW,
    TranslateMessage, ES_AUTOHSCROLL, ES_PASSWORD, MSG, WINDOW_EX_STYLE, WM_CLOSE, WM_QUIT,
    WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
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

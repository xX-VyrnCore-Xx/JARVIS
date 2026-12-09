//! The coloured frame around the window JARVIS is working on (slice 9-2). Four thin bars, always on top,
//! that take no focus and no mouse input (clicks go through them). It changes nothing in the other
//! program: it only shows where JARVIS is working. It ends by itself after `ms`, when the window is
//! gone, or when the core stops the helper.

use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowRect, IsWindow,
    PeekMessageW, RegisterClassW, SetLayeredWindowAttributes, SetWindowPos, TranslateMessage,
    UnregisterClassW, HWND_TOPMOST, LWA_ALPHA, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};

/// The class name of the four bars: the test (and nothing else) looks them up by it.
pub const CLASS: windows::core::PCWSTR = w!("JarvisFrame");
const BAR: i32 = 4;
/// Amber, as COLORREF (0x00BBGGRR): visible on light and dark windows; the shape (a thick border) is the
/// cue too, not the colour alone.
const AMBER: u32 = 0x0055_ADF6;

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the default handling for every message; the bars have no behaviour of their own.
    unsafe { DefWindowProcW(h, m, wp, lp) }
}

fn bounds(target: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    // SAFETY: `r` is a valid out structure of exactly the size given; the attribute only reads the window's frame.
    let ok = unsafe {
        DwmGetWindowAttribute(
            target,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::from_mut(&mut r).cast::<c_void>(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    // SAFETY: `r` is a valid out structure; this only reads the window's rectangle.
    if ok || unsafe { GetWindowRect(target, &mut r) }.is_ok() {
        Some(r)
    } else {
        None
    }
}

/// Where the four bars go for a window rectangle: top, bottom, left, right as (x, y, width, height).
pub fn bars(r: &RECT) -> [(i32, i32, i32, i32); 4] {
    let (w, h) = (
        (r.right - r.left).max(2 * BAR),
        (r.bottom - r.top).max(2 * BAR),
    );
    [
        (r.left, r.top, w, BAR),
        (r.left, r.bottom - BAR, w, BAR),
        (r.left, r.top, BAR, h),
        (r.right - BAR, r.top, BAR, h),
    ]
}

pub fn frame(window: &str, ms: u64) -> Result<(), String> {
    let handle = window
        .parse::<isize>()
        .map_err(|_| "a window handle is a number".to_string())?;
    let target = HWND(handle as *mut c_void);
    // SAFETY: only asks whether the handle still names a window.
    if !unsafe { IsWindow(Some(target)) }.as_bool() {
        return Err("that window is gone".into());
    }
    // SAFETY: no arguments that can be invalid; asks for this program's own module handle.
    let hinst = unsafe { GetModuleHandleW(None) }.map_err(|_| "no module".to_string())?;
    // SAFETY: creates a plain brush; it is deleted below.
    let brush = unsafe { CreateSolidBrush(COLORREF(AMBER)) };
    let class = WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: hinst.into(),
        lpszClassName: CLASS,
        hbrBackground: brush,
        ..Default::default()
    };
    // SAFETY: `class` is fully initialised and its window procedure only calls the default handler.
    if unsafe { RegisterClassW(&class) } == 0 {
        // SAFETY: the brush was made above and is not in use.
        let _ = unsafe { DeleteObject(brush.into()) };
        return Err("the frame could not be set up".into());
    }
    let mut bar_windows = Vec::new();
    let mut failed = false;
    for _ in 0..4 {
        // SAFETY: a top-level pop-up of the class registered above, owned by this thread; the arguments are plain data.
        let made = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT
                    | WS_EX_LAYERED,
                CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinst.into()),
                None,
            )
        };
        match made {
            Ok(h) => {
                // SAFETY: `h` was just created by this thread; opaque is the plain case.
                let _ = unsafe { SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA) };
                bar_windows.push(h);
            }
            Err(_) => failed = true,
        }
    }
    let end = Instant::now() + Duration::from_millis(ms);
    let mut last: Option<RECT> = None;
    let mut ended_by_window = false;
    while !failed && Instant::now() < end {
        // SAFETY: only asks whether the handle still names a window.
        if !unsafe { IsWindow(Some(target)) }.as_bool() {
            ended_by_window = true;
            break;
        }
        if let Some(r) = bounds(target) {
            let moved = last.is_none_or(|l| {
                (l.left, l.top, l.right, l.bottom) != (r.left, r.top, r.right, r.bottom)
            });
            if moved {
                for (h, (x, y, cw, ch)) in bar_windows.iter().zip(bars(&r)) {
                    // SAFETY: moves and shows a bar this thread owns without activating it.
                    let _ = unsafe {
                        SetWindowPos(
                            *h,
                            Some(HWND_TOPMOST),
                            x,
                            y,
                            cw,
                            ch,
                            SWP_NOACTIVATE | SWP_SHOWWINDOW,
                        )
                    };
                }
                last = Some(r);
            }
        }
        let mut msg = MSG::default();
        // SAFETY: drains this thread's own messages into a valid MSG.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            // SAFETY: `msg` was just filled in by the call above.
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    for h in bar_windows {
        // SAFETY: destroys a bar this thread created.
        let _ = unsafe { DestroyWindow(h) };
    }
    // SAFETY: the bars are gone, so the class and brush are no longer in use.
    unsafe {
        let _ = UnregisterClassW(CLASS, Some(hinst.into()));
        let _ = DeleteObject(brush.into());
    }
    if failed {
        Err("the frame could not be drawn".into())
    } else if ended_by_window {
        Err("that window is gone".into())
    } else {
        Ok(())
    }
}

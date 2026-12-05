//! Watching another process (ADR-022): the daemon uses it to stop when the app that started it is
//! gone (`jarvisd --exit-with-parent`), as the parent-pid check does on Unix. The handle is taken once,
//! so a later process that reuses the id is never mistaken for the original one.

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};

/// A held handle to a process; it can tell whether the process has ended.
pub struct ProcessWatch(HANDLE);

// SAFETY: a process handle is just a kernel object reference; it may be used from any thread.
unsafe impl Send for ProcessWatch {}
// SAFETY: WaitForSingleObject on a process handle is safe to call concurrently.
unsafe impl Sync for ProcessWatch {}

impl ProcessWatch {
    /// Watches the process with this id; fails if it does not exist or may not be waited on.
    pub fn open(pid: u32) -> std::io::Result<Self> {
        // SAFETY: plain call with an access right, no inheritance and a process id.
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        if h.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self(h))
    }

    /// Watches the process that started this one. Fails if it is already gone or unknown.
    pub fn parent() -> std::io::Result<Self> {
        Self::open(parent_id()?)
    }

    /// True once the process has ended.
    pub fn has_ended(&self) -> bool {
        // SAFETY: `self.0` is a valid process handle owned by this value; a zero timeout only polls.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for ProcessWatch {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `open` and is closed exactly once, here.
        unsafe { CloseHandle(self.0) };
    }
}

/// The id of the process that started this one, from a snapshot of the process list.
pub fn parent_id() -> std::io::Result<u32> {
    // SAFETY: GetCurrentProcessId has no preconditions.
    let me = unsafe { GetCurrentProcessId() };
    // SAFETY: a snapshot of the process list; the handle is checked and closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    let mut e = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = None;
    // SAFETY: `snap` is a valid snapshot handle and `e` is a properly sized entry that outlives the calls.
    let mut ok = unsafe { Process32FirstW(snap, &mut e) };
    while ok != 0 {
        if e.th32ProcessID == me {
            found = Some(e.th32ParentProcessID);
            break;
        }
        // SAFETY: as above.
        ok = unsafe { Process32NextW(snap, &mut e) };
    }
    // SAFETY: `snap` was returned by CreateToolhelp32Snapshot and is closed exactly once.
    unsafe { CloseHandle(snap) };
    found.ok_or_else(|| std::io::Error::other("own process not in the process list"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn a_watch_sees_a_process_end_and_the_parent_is_found() {
        let mut child = Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let w = ProcessWatch::open(child.id()).unwrap();
        assert!(!w.has_ended());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(w.has_ended());
        // The test process has a parent (cargo or a shell) that is still running.
        let p = ProcessWatch::parent().unwrap();
        assert!(!p.has_ended());
        assert!(ProcessWatch::open(u32::MAX - 1).is_err());
    }
}

//! Windows worker isolation, step 1: a job object (ADR-031).
//!
//! The worker is started suspended, put into a job object with limits, then resumed. Closing the job
//! (or dropping `Confined`) kills the worker, so it cannot outlive the core. If any step fails the
//! worker is killed and an error is returned: there is no unconfined fallback. `unsafe` is allowed
//! only in this crate; every block has a `// SAFETY:` comment (enforced by clippy).
//! Not yet here: the restricted token and low integrity level (ADR-031 step 2), AppContainer (step C).
#![cfg(windows)]

use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
};
use windows_sys::Win32::System::Threading::{
    OpenThread, ResumeThread, CREATE_NO_WINDOW, CREATE_SUSPENDED, THREAD_SUSPEND_RESUME,
};

/// Limits applied to the worker. Zero means "no limit" for that field.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Most processes alive in the job at once (the worker itself counts as one).
    pub max_processes: u32,
    /// Most memory one process may commit, in bytes.
    pub process_memory_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_processes: 1,
            process_memory_bytes: 512 * 1024 * 1024,
        }
    }
}

/// A running worker inside its job. Dropping it closes the job, which kills the worker.
pub struct Confined {
    pub child: Child,
    job: HANDLE,
}

impl Drop for Confined {
    fn drop(&mut self) {
        // SAFETY: `job` was returned by CreateJobObjectW and is closed exactly once, here.
        unsafe { CloseHandle(self.job) };
    }
}

/// Start `cmd` suspended, confine it in a job with `limits`, then let it run.
pub fn spawn_confined(cmd: &mut Command, limits: Limits) -> io::Result<Confined> {
    cmd.creation_flags(CREATE_SUSPENDED | CREATE_NO_WINDOW);
    let mut child = cmd.spawn()?;
    match confine(&child, limits) {
        Ok(job) => {
            let mut c = Confined { child, job };
            if let Err(e) = resume(c.child.id()) {
                let _ = c.child.kill();
                return Err(e);
            }
            Ok(c)
        }
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(e)
        }
    }
}

fn confine(child: &Child, limits: Limits) -> io::Result<HANDLE> {
    // SAFETY: no security attributes and no name; the returned handle is checked below.
    let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: an all-zero JOBOBJECT_EXTENDED_LIMIT_INFORMATION is a valid value (plain integers).
    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if limits.max_processes > 0 {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = limits.max_processes;
    }
    if limits.process_memory_bytes > 0 {
        info.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = limits.process_memory_bytes;
    }
    // SAFETY: `job` is a valid job handle and `info` is a properly sized struct that outlives the call.
    let ok = unsafe {
        SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };
    if ok == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: `job` is valid and not used again.
        unsafe { CloseHandle(job) };
        return Err(e);
    }
    // SAFETY: both handles are valid; the child handle is owned by `child`, which outlives the call.
    let ok = unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) };
    if ok == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: `job` is valid and not used again.
        unsafe { CloseHandle(job) };
        return Err(e);
    }
    Ok(job)
}

/// Resume every (suspended) thread of the process; a freshly created process has just one.
fn resume(pid: u32) -> io::Result<()> {
    // SAFETY: a snapshot of all threads; the handle is checked and closed below.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    let mut e = THREADENTRY32 {
        dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
        ..Default::default()
    };
    let mut resumed = false;
    // SAFETY: `snap` is a valid snapshot and `e` is a properly sized entry that outlives the calls.
    let mut ok = unsafe { Thread32First(snap, &mut e) };
    while ok != 0 {
        if e.th32OwnerProcessID == pid {
            // SAFETY: opens a thread by id; the handle is checked and closed below.
            let t = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, e.th32ThreadID) };
            if !t.is_null() {
                // SAFETY: `t` is a valid thread handle with suspend/resume access.
                if unsafe { ResumeThread(t) } != u32::MAX {
                    resumed = true;
                }
                // SAFETY: `t` is valid and closed exactly once.
                unsafe { CloseHandle(t) };
            }
        }
        // SAFETY: as above.
        ok = unsafe { Thread32Next(snap, &mut e) };
    }
    // SAFETY: `snap` was returned by CreateToolhelp32Snapshot and is closed exactly once.
    unsafe { CloseHandle(snap) };
    if resumed {
        Ok(())
    } else {
        Err(io::Error::other("could not resume the confined worker"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_confined_worker_runs_and_reports_its_exit_code() {
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "exit 7"]);
        let mut c = spawn_confined(&mut cmd, Limits::default()).expect("spawn");
        let st = c.child.wait().expect("wait");
        assert_eq!(st.code(), Some(7));
    }

    #[test]
    fn closing_the_job_kills_the_worker_so_it_cannot_outlive_the_core() {
        let mut cmd = Command::new("ping");
        cmd.args(["-n", "60", "127.0.0.1"]);
        let mut c = spawn_confined(&mut cmd, Limits::default()).expect("spawn");
        assert!(c.child.try_wait().expect("poll").is_none(), "still running");
        // Take the child out so it can be polled after the job is closed by dropping `c`.
        let placeholder = Command::new("cmd")
            .args(["/c", "exit 0"])
            .spawn()
            .expect("spawn");
        let mut child = std::mem::replace(&mut c.child, placeholder);
        drop(c);
        let start = Instant::now();
        loop {
            if child.try_wait().expect("poll").is_some() {
                break;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the worker was still alive after the job closed"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

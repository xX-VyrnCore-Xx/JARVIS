//! Windows worker isolation, step 1: a job object (ADR-031).
//!
//! The worker is started suspended, put into a job object with limits, then resumed. Closing the job
//! (or dropping `Confined`) kills the worker, so it cannot outlive the core. If any step fails the
//! worker is killed and an error is returned: there is no unconfined fallback. `unsafe` is allowed
//! only in this crate; every block has a `// SAFETY:` comment (enforced by clippy).
//! Step 2 (`spawn_restricted`): the worker also runs under a restricted token (privileges removed)
//! at low integrity. Step C (`appcontainer`): the worker runs in an AppContainer with no capabilities
//! (no network, no access to anything the owner did not grant to its SID).
#![cfg(windows)]

mod appcontainer;
pub use appcontainer::{run_captured_in, run_isolated, AppContainer, IsolatedRun};

use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Security::{
    CreateRestrictedToken, GetLengthSid, SetTokenInformation, TokenIntegrityLevel,
    DISABLE_MAX_PRIVILEGE, SID_AND_ATTRIBUTES, TOKEN_ADJUST_DEFAULT, TOKEN_ASSIGN_PRIMARY,
    TOKEN_DUPLICATE, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, OpenThread,
    ResumeThread, TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_SUSPENDED,
    PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW, THREAD_SUSPEND_RESUME,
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
    match confine(child.as_raw_handle() as HANDLE, limits) {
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

fn confine(process: HANDLE, limits: Limits) -> io::Result<HANDLE> {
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
    // SAFETY: both handles are valid; the process handle is owned by the caller, which outlives the call.
    let ok = unsafe { AssignProcessToJobObject(job, process) };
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

/// `SE_GROUP_INTEGRITY`: the attribute of the integrity label in a token.
const SE_GROUP_INTEGRITY: u32 = 0x20;
const STILL_ACTIVE: u32 = 259;
/// SID of the "Low Mandatory Level" integrity group.
const LOW_INTEGRITY_SID: &str = "S-1-16-4096";
/// SID of the built-in Administrators group.
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Quote one argument by the rules of the Windows command line (CommandLineToArgvW).
fn quote_arg(a: &str) -> String {
    if !a.is_empty() && !a.contains([' ', '\t', '"']) {
        return a.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in a.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// A worker running under a restricted, low-integrity token inside a job.
pub struct Restricted {
    process: HANDLE,
    job: HANDLE,
}

impl Restricted {
    /// Wait up to `timeout`; the exit code if the worker ended, `None` if it is still running.
    pub fn wait(&self, timeout: std::time::Duration) -> io::Result<Option<u32>> {
        let ms = timeout.as_millis().min(u32::MAX as u128 - 1) as u32;
        // SAFETY: `process` is a valid process handle owned by `self`.
        unsafe { WaitForSingleObject(self.process, ms) };
        let mut code = 0u32;
        // SAFETY: `process` is valid and `code` is a valid out pointer.
        if unsafe { GetExitCodeProcess(self.process, &mut code) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(if code == STILL_ACTIVE {
            None
        } else {
            Some(code)
        })
    }
}

impl Drop for Restricted {
    fn drop(&mut self) {
        // SAFETY: both handles are valid and closed exactly once; closing the job kills the worker.
        unsafe {
            CloseHandle(self.job);
            CloseHandle(self.process);
        }
    }
}

/// What a finished (or timed-out) restricted run produced.
#[derive(Debug, Default)]
pub struct Captured {
    pub status: Option<u32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub timed_out: bool,
}

/// One anonymous pipe: (read end for us, write end for the worker). Only the write end is inheritable.
fn pipe() -> io::Result<(HANDLE, HANDLE)> {
    let sa = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: std::ptr::null_mut(),
        bInheritHandle: 1,
    };
    let (mut r, mut w): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
    // SAFETY: both out pointers are valid and `sa` outlives the call.
    if unsafe { CreatePipe(&mut r, &mut w, &sa, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `r` is a valid handle; clearing the flag keeps the worker from inheriting our read end.
    if unsafe { SetHandleInformation(r, HANDLE_FLAG_INHERIT, 0) } == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: both handles are valid and not used again.
        unsafe {
            CloseHandle(r);
            CloseHandle(w);
        }
        return Err(e);
    }
    Ok((r, w))
}

fn reader(h: HANDLE, max: usize) -> std::thread::JoinHandle<Vec<u8>> {
    use std::io::Read;
    use std::os::windows::io::FromRawHandle;
    let raw = h as usize;
    std::thread::spawn(move || {
        // SAFETY: `raw` is the read end of a pipe, owned by this thread from here on and closed on drop.
        let mut f = unsafe { std::fs::File::from_raw_handle(raw as _) };
        let mut buf = Vec::new();
        let _ = f.by_ref().take(max as u64).read_to_end(&mut buf);
        let _ = io::copy(&mut f, &mut io::sink()); // keep draining so the worker never blocks
        buf
    })
}

/// Run `exe` confined (restricted token, low integrity, job limits), collect at most `max_out` bytes
/// of each output stream, and stop it after `timeout`. The worker has no standard input.
pub fn run_captured(
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    limits: Limits,
    timeout: std::time::Duration,
    max_out: usize,
) -> io::Result<Captured> {
    capture_with(timeout, max_out, |oe| {
        spawn_inner(exe, args, cwd, limits, oe)
    })
}

/// The shared capture loop: wire two pipes to the worker `spawn` starts, collect, enforce the timeout.
fn capture_with(
    timeout: std::time::Duration,
    max_out: usize,
    spawn: impl FnOnce(Option<(HANDLE, HANDLE)>) -> io::Result<Restricted>,
) -> io::Result<Captured> {
    let (out_r, out_w) = pipe()?;
    let (err_r, err_w) = match pipe() {
        Ok(p) => p,
        Err(e) => {
            // SAFETY: both handles are valid and not used again.
            unsafe {
                CloseHandle(out_r);
                CloseHandle(out_w);
            }
            return Err(e);
        }
    };
    let started = spawn(Some((out_w, err_w)));
    // SAFETY: the worker holds its own copies; ours must close so the readers see end-of-file.
    unsafe {
        CloseHandle(out_w);
        CloseHandle(err_w);
    }
    let run = match started {
        Ok(r) => r,
        Err(e) => {
            // SAFETY: both read ends are valid and not used again.
            unsafe {
                CloseHandle(out_r);
                CloseHandle(err_r);
            }
            return Err(e);
        }
    };
    let (out_t, err_t) = (reader(out_r, max_out), reader(err_r, max_out));
    let t0 = std::time::Instant::now();
    let (status, timed_out) = loop {
        if let Some(c) = run.wait(std::time::Duration::from_millis(10))? {
            break (Some(c), false);
        }
        if t0.elapsed() > timeout {
            break (None, true);
        }
    };
    drop(run); // closing the job kills the worker if it is still running
    Ok(Captured {
        status,
        stdout: out_t.join().unwrap_or_default(),
        stderr: err_t.join().unwrap_or_default(),
        timed_out,
    })
}

/// A copy of the current process token with privileges removed and the integrity level set to low.
fn restricted_low_token() -> io::Result<HANDLE> {
    let mut base: HANDLE = std::ptr::null_mut();
    // SAFETY: the current process pseudo-handle is always valid; `base` is a valid out pointer.
    let ok = unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT,
            &mut base,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let admins_text = wide(ADMINISTRATORS_SID);
    let mut admins = std::ptr::null_mut();
    // SAFETY: `admins_text` is a NUL-terminated string; `admins` receives a buffer freed with LocalFree below.
    if unsafe { ConvertStringSidToSidW(admins_text.as_ptr(), &mut admins) } == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: `base` is valid and not used again.
        unsafe { CloseHandle(base) };
        return Err(e);
    }
    let disable = [SID_AND_ATTRIBUTES {
        Sid: admins,
        Attributes: 0,
    }];
    let mut restricted: HANDLE = std::ptr::null_mut();
    // SAFETY: `base` is a valid token; `disable` holds one valid SID (the Administrators group becomes
    // deny-only, so the worker cannot use it to gain access); `restricted` is an out pointer.
    let ok = unsafe {
        CreateRestrictedToken(
            base,
            DISABLE_MAX_PRIVILEGE,
            1,
            disable.as_ptr(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            &mut restricted,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: `base` is valid and not used again; `admins` was allocated by ConvertStringSidToSidW.
    unsafe {
        CloseHandle(base);
        LocalFree(admins as _);
    }
    if ok == 0 {
        return Err(err);
    }
    if let Err(e) = set_low_integrity(restricted) {
        // SAFETY: `restricted` is valid and not used again.
        unsafe { CloseHandle(restricted) };
        return Err(e);
    }
    Ok(restricted)
}

fn set_low_integrity(token: HANDLE) -> io::Result<()> {
    let sid_text = wide(LOW_INTEGRITY_SID);
    let mut sid = std::ptr::null_mut();
    // SAFETY: `sid_text` is a NUL-terminated string; `sid` receives a buffer freed with LocalFree below.
    if unsafe { ConvertStringSidToSidW(sid_text.as_ptr(), &mut sid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let label = TOKEN_MANDATORY_LABEL {
        Label: SID_AND_ATTRIBUTES {
            Sid: sid,
            Attributes: SE_GROUP_INTEGRITY,
        },
    };
    // SAFETY: `sid` is a valid SID returned above.
    let sid_len = unsafe { GetLengthSid(sid) };
    // SAFETY: `token` is valid and `label` outlives the call; the size covers the struct and its SID.
    let ok = unsafe {
        SetTokenInformation(
            token,
            TokenIntegrityLevel,
            &label as *const _ as *const _,
            std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 + sid_len,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: `sid` was allocated by ConvertStringSidToSidW and is freed once.
    unsafe { LocalFree(sid as _) };
    if ok == 0 {
        Err(err)
    } else {
        Ok(())
    }
}

/// Start `exe` with `args` under a restricted, low-integrity token, suspended, in a job with
/// `limits`, then let it run. Any failure kills the worker and returns an error (fail closed).
pub fn spawn_restricted(
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    limits: Limits,
) -> io::Result<Restricted> {
    spawn_inner(exe, args, cwd, limits, None)
}

/// Like `spawn_restricted`, with the worker's standard output and error sent to the given handles
/// (inheritable write ends of pipes); it has no standard input.
fn spawn_inner(
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    limits: Limits,
    out_err: Option<(HANDLE, HANDLE)>,
) -> io::Result<Restricted> {
    let token = restricted_low_token()?;
    let mut cmdline = quote_arg(&exe.to_string_lossy());
    for a in args {
        cmdline.push(' ');
        cmdline.push_str(&quote_arg(a));
    }
    let mut cmdline = wide(&cmdline);
    let exe_w = wide(&exe.to_string_lossy());
    let cwd_w = cwd.map(|c| wide(&c.to_string_lossy()));
    let mut si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    if let Some((o, e)) = out_err {
        si.dwFlags = STARTF_USESTDHANDLES;
        si.hStdOutput = o;
        si.hStdError = e;
    }
    let inherit = i32::from(out_err.is_some());
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: all strings are NUL-terminated and outlive the call, `cmdline` is writable as required,
    // only the two pipe ends marked inheritable are inherited (none without `out_err`), and `si` and
    // `pi` are properly sized.
    let ok = unsafe {
        CreateProcessAsUserW(
            token,
            exe_w.as_ptr(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            inherit,
            CREATE_SUSPENDED | CREATE_NO_WINDOW,
            std::ptr::null(),
            cwd_w.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            &si,
            &mut pi,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: `token` is valid and not used again.
    unsafe { CloseHandle(token) };
    if ok == 0 {
        return Err(err);
    }
    adopt(pi, limits)
}

/// Put a freshly created suspended process into its job, then resume it. Any failure kills it.
fn adopt(pi: PROCESS_INFORMATION, limits: Limits) -> io::Result<Restricted> {
    let job = match confine(pi.hProcess, limits) {
        Ok(j) => j,
        Err(e) => {
            // SAFETY: the handles come from CreateProcessAsUserW and are closed once; the process is killed.
            unsafe {
                TerminateProcess(pi.hProcess, 1);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
            }
            return Err(e);
        }
    };
    let r = Restricted {
        process: pi.hProcess,
        job,
    };
    // SAFETY: `hThread` is the suspended main thread returned above.
    let resumed = unsafe { ResumeThread(pi.hThread) };
    // SAFETY: `hThread` is valid and closed exactly once.
    unsafe { CloseHandle(pi.hThread) };
    if resumed == u32::MAX {
        return Err(io::Error::last_os_error()); // dropping `r` closes the job and kills the worker
    }
    Ok(r)
}

/// Let a low-integrity worker write inside `dir` (and below): label the folder "low" with the
/// no-write-up policy (ADR-031). Everything else the user owns stays unwritable to the worker.
pub fn grant_folder(dir: &Path) -> io::Result<()> {
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{GetSecurityDescriptorSacl, LABEL_SECURITY_INFORMATION};
    let sddl = wide("S:(ML;OICI;NW;;;LW)");
    let mut sd = std::ptr::null_mut();
    // SAFETY: `sddl` is a NUL-terminated string; `sd` receives a buffer freed with LocalFree below.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut present = 0i32;
    let mut defaulted = 0i32;
    let mut sacl = std::ptr::null_mut();
    // SAFETY: `sd` is the valid descriptor from above; the out pointers are valid.
    let ok = unsafe { GetSecurityDescriptorSacl(sd, &mut present, &mut sacl, &mut defaulted) };
    let mut result = if ok == 0 || present == 0 {
        Err(io::Error::other("no label in the descriptor"))
    } else {
        Ok(())
    };
    if result.is_ok() {
        let path = wide(&dir.to_string_lossy());
        // SAFETY: `path` is NUL-terminated and `sacl` points into `sd`, which is still alive.
        let rc = unsafe {
            SetNamedSecurityInfoW(
                path.as_ptr() as _,
                SE_FILE_OBJECT,
                LABEL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                sacl,
            )
        };
        if rc != 0 {
            result = Err(io::Error::from_raw_os_error(rc as i32));
        }
    }
    // SAFETY: `sd` was allocated by the conversion call and is freed once.
    unsafe { LocalFree(sd as _) };
    result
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

    #[test]
    fn a_restricted_worker_runs_at_low_integrity_and_reports_its_exit_code() {
        let args = ["/c".to_string(), "exit 5".to_string()];
        let exe = std::path::PathBuf::from(
            std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
        );
        let r = spawn_restricted(&exe, &args, None, Limits::default()).expect("spawn");
        let code = r.wait(Duration::from_secs(10)).expect("wait");
        assert_eq!(code, Some(5));
    }

    #[test]
    fn the_restricted_token_really_has_the_low_integrity_label() {
        use windows_sys::Win32::Security::{
            GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation,
        };
        let token = restricted_low_token().expect("token");
        let mut buf = vec![0u8; 256];
        let mut got = 0u32;
        // SAFETY: `token` is valid; `buf` is a writable buffer of the stated size; `got` is an out pointer.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenIntegrityLevel,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut got,
            )
        };
        assert_ne!(ok, 0, "GetTokenInformation: {}", io::Error::last_os_error());
        // SAFETY: the buffer now holds a TOKEN_MANDATORY_LABEL whose SID points inside the buffer.
        let rid = unsafe {
            let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
            let n = *GetSidSubAuthorityCount(label.Label.Sid);
            *GetSidSubAuthority(label.Label.Sid, u32::from(n) - 1)
        };
        // SAFETY: `token` is valid and not used again.
        unsafe { CloseHandle(token) };
        assert_eq!(rid, 0x1000, "SECURITY_MANDATORY_LOW_RID");
    }

    #[test]
    fn arguments_are_quoted_for_the_windows_command_line() {
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg("a b"), "\"a b\"");
        assert_eq!(quote_arg("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quote_arg(""), "\"\"");
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let d =
            std::env::temp_dir().join(format!("jarvis-winsandbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("mkdir");
        d
    }

    fn run_write(dir: &Path) -> Option<u32> {
        let exe = std::path::PathBuf::from(
            std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
        );
        let target = dir.join("out.txt");
        let args = [
            "/c".to_string(),
            format!("echo hi > {}", quote_arg(&target.to_string_lossy())),
        ];
        let r = spawn_restricted(&exe, &args, None, Limits::default()).expect("spawn");
        r.wait(Duration::from_secs(20)).expect("wait")
    }

    #[test]
    fn the_worker_cannot_write_outside_a_granted_folder() {
        let d = scratch("denied");
        let code = run_write(&d);
        assert_ne!(code, Some(0), "write must fail");
        assert!(!d.join("out.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_worker_can_write_inside_a_granted_folder() {
        let d = scratch("granted");
        grant_folder(&d).expect("grant");
        let code = run_write(&d);
        assert_eq!(code, Some(0));
        assert!(d.join("out.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_administrators_group_is_deny_only_in_the_restricted_token() {
        use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
        const SE_GROUP_USE_FOR_DENY_ONLY: u32 = 0x10;
        use windows_sys::Win32::Security::{GetTokenInformation, TokenGroups, TOKEN_GROUPS};
        let token = restricted_low_token().expect("token");
        let mut buf = vec![0u8; 8192];
        let mut got = 0u32;
        // SAFETY: `token` is valid; `buf` is writable with the stated size; `got` is an out pointer.
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenGroups,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut got,
            )
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        let mut found = false;
        // SAFETY: the buffer holds a TOKEN_GROUPS whose entries and SIDs live inside it.
        unsafe {
            let g = &*(buf.as_ptr() as *const TOKEN_GROUPS);
            for i in 0..g.GroupCount as usize {
                let e = &*g.Groups.as_ptr().add(i);
                let mut text = std::ptr::null_mut();
                if ConvertSidToStringSidW(e.Sid, &mut text) != 0 {
                    let mut n = 0;
                    while *text.add(n) != 0 {
                        n += 1;
                    }
                    let name = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
                    LocalFree(text as _);
                    if name == ADMINISTRATORS_SID {
                        found = true;
                        assert_ne!(
                            e.Attributes & SE_GROUP_USE_FOR_DENY_ONLY,
                            0,
                            "must be deny-only"
                        );
                    }
                }
            }
            CloseHandle(token);
        }
        // A non-administrator account has no such group at all; then there is nothing to deny.
        let _ = found;
    }

    #[test]
    fn a_captured_run_returns_the_output_and_the_exit_code() {
        let exe = std::path::PathBuf::from(
            std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
        );
        let args = [
            "/c".to_string(),
            "echo hello & echo oops 1>&2 & exit 3".to_string(),
        ];
        let c = run_captured(
            &exe,
            &args,
            None,
            Limits::default(),
            Duration::from_secs(20),
            4096,
        )
        .expect("run");
        assert_eq!(c.status, Some(3));
        assert!(String::from_utf8_lossy(&c.stdout).contains("hello"));
        assert!(String::from_utf8_lossy(&c.stderr).contains("oops"));
        assert!(!c.timed_out);
    }

    #[test]
    fn a_captured_run_that_never_ends_is_stopped_at_the_timeout() {
        let exe = std::path::PathBuf::from(
            std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
        );
        let args = ["/c".to_string(), "ping -n 60 127.0.0.1 >NUL".to_string()];
        let t0 = Instant::now();
        let c = run_captured(
            &exe,
            &args,
            None,
            Limits {
                max_processes: 0,
                ..Limits::default()
            },
            Duration::from_millis(500),
            4096,
        )
        .expect("run");
        assert!(c.timed_out);
        assert!(t0.elapsed() < Duration::from_secs(15));
    }
}

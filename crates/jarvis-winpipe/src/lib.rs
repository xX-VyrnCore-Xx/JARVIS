//! The Windows named pipe under the local IPC protocol (docs/06-platforms/WINDOWS.md, ADR-020).
//!
//! This is the only crate in the workspace where `unsafe` is allowed, because the Win32 pipe calls
//! need it. Every `unsafe` block carries a `// SAFETY:` comment (enforced by clippy), the crate is
//! small, and it holds no protocol logic: it only gives `jarvis-ipc` a stream, a listener and a few
//! helpers. Who may connect is decided by the pipe's access list (the current user only), remote
//! clients are rejected, and the first instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE` so
//! another process cannot take the name. The session token in `jarvis-ipc` is a second check.
#![cfg(windows)]

pub mod cred;
pub mod process;
pub mod shell;

use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    CloseHandle, LocalFree, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_NO_DATA,
    ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE,
    HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::Cryptography::{
    BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, OPEN_EXISTING,
    PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PeekNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::System::IO::CancelIoEx;

/// One end of a pipe. Clones share the handle; it is closed when the last one is dropped.
struct Raw {
    h: HANDLE,
    closed: AtomicBool,
    timed_out: AtomicBool,
}
// SAFETY: a pipe HANDLE is an opaque kernel object id; the Win32 pipe calls used here are
// thread-safe on one handle, and the fields next to it are atomics.
unsafe impl Send for Raw {}
// SAFETY: as above.
unsafe impl Sync for Raw {}
impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed once.
        unsafe { CloseHandle(self.h) };
    }
}

pub struct Stream {
    raw: Arc<Raw>,
    read_to: Option<Duration>,
    write_to: Option<Duration>,
}

impl Stream {
    fn new(h: HANDLE) -> Self {
        Self {
            raw: Arc::new(Raw {
                h,
                closed: AtomicBool::new(false),
                timed_out: AtomicBool::new(false),
            }),
            read_to: None,
            write_to: None,
        }
    }

    pub fn try_clone(&self) -> std::io::Result<Self> {
        Ok(Self {
            raw: self.raw.clone(),
            read_to: self.read_to,
            write_to: self.write_to,
        })
    }

    pub fn set_read_timeout(&mut self, d: Option<Duration>) -> std::io::Result<()> {
        self.read_to = d;
        Ok(())
    }

    pub fn set_write_timeout(&mut self, d: Option<Duration>) -> std::io::Result<()> {
        self.write_to = d;
        Ok(())
    }

    /// Ends the connection for every clone: a reader waiting on it returns an error.
    pub fn shutdown(&self, _how: std::net::Shutdown) -> std::io::Result<()> {
        self.raw.closed.store(true, Ordering::SeqCst);
        // SAFETY: cancelling pending I/O on a handle this value owns.
        unsafe { CancelIoEx(self.raw.h, null()) };
        Ok(())
    }
}

fn broken(code: u32) -> bool {
    matches!(
        code,
        ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA
    )
}

impl Read for Stream {
    /// Waits for data in small steps so a timeout and `shutdown` can end the wait; the read
    /// itself is only issued when bytes are already there, so it never blocks.
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let deadline = self.read_to.map(|d| Instant::now() + d);
        let mut wait = Duration::from_millis(1);
        loop {
            if self.raw.closed.load(Ordering::SeqCst) {
                return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted));
            }
            let mut avail = 0u32;
            // SAFETY: valid handle, valid out pointer, no buffer requested.
            let ok = unsafe {
                PeekNamedPipe(
                    self.raw.h,
                    null_mut(),
                    0,
                    null_mut(),
                    &mut avail,
                    null_mut(),
                )
            };
            if ok == 0 {
                let e = std::io::Error::last_os_error();
                return if broken(u32::try_from(e.raw_os_error().unwrap_or(0)).unwrap_or(0)) {
                    Ok(0)
                } else {
                    Err(e)
                };
            }
            if avail > 0 {
                let n = avail.min(u32::try_from(buf.len()).unwrap_or(u32::MAX));
                let mut got = 0u32;
                // SAFETY: `buf` has room for `n` bytes and the handle is valid.
                let ok = unsafe {
                    ReadFile(self.raw.h, buf.as_mut_ptr().cast(), n, &mut got, null_mut())
                };
                if ok == 0 {
                    let e = std::io::Error::last_os_error();
                    return if broken(u32::try_from(e.raw_os_error().unwrap_or(0)).unwrap_or(0)) {
                        Ok(0)
                    } else {
                        Err(e)
                    };
                }
                return Ok(got as usize);
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                return Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
            }
            std::thread::sleep(wait);
            wait = (wait * 2).min(Duration::from_millis(20));
        }
    }
}

impl Write for Stream {
    /// A write that makes no progress for the write timeout is cancelled, so a peer that stops
    /// reading cannot hold the server.
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.raw.closed.load(Ordering::SeqCst) {
            return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted));
        }
        self.raw.timed_out.store(false, Ordering::SeqCst);
        let done = Arc::new(AtomicBool::new(false));
        let watchdog = self.write_to.map(|d| {
            let (raw, done) = (self.raw.clone(), done.clone());
            std::thread::spawn(move || {
                let end = Instant::now() + d;
                while Instant::now() < end {
                    if done.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                if !done.load(Ordering::SeqCst) {
                    raw.timed_out.store(true, Ordering::SeqCst);
                    // SAFETY: cancelling the pending write on a live handle.
                    unsafe { CancelIoEx(raw.h, null()) };
                }
            })
        });
        let mut wrote = 0u32;
        // SAFETY: `buf` is valid for its length and the handle is valid.
        let ok = unsafe {
            WriteFile(
                self.raw.h,
                buf.as_ptr().cast(),
                u32::try_from(buf.len()).unwrap_or(u32::MAX),
                &mut wrote,
                null_mut(),
            )
        };
        done.store(true, Ordering::SeqCst);
        if let Some(w) = watchdog {
            let _ = w.join();
        }
        if ok == 0 {
            if self.raw.timed_out.load(Ordering::SeqCst) {
                return Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
            }
            return Err(std::io::Error::last_os_error());
        }
        Ok(wrote as usize)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The pipe name for a directory: stable for the same path, and only letters and digits.
fn pipe_name(dir: &Path) -> Vec<u16> {
    // FNV-1a over the lowercase path: the same input always gives the same name, whatever the
    // compiler version, so a client and a server built apart still meet.
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in dir.to_string_lossy().to_lowercase().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    wide(&format!("\\\\.\\pipe\\jarvis-{h:016x}"))
}

/// The access list of the pipe: full access for the current user and nobody else.
struct Acl {
    sa: SECURITY_ATTRIBUTES,
}
// SAFETY: the descriptor is allocated once, never changed after construction, and only read by
// CreateNamedPipeW; it is freed once in Drop.
unsafe impl Send for Acl {}
// SAFETY: as above.
unsafe impl Sync for Acl {}

impl Acl {
    fn for_current_user() -> std::io::Result<Self> {
        let sid = current_sid_string()?;
        let sddl = wide(&format!("D:P(A;;GA;;;{sid})"));
        let mut sd = null_mut();
        // SAFETY: `sddl` is NUL terminated; `sd` receives a LocalAlloc'd descriptor.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Self {
            sa: SECURITY_ATTRIBUTES {
                nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
                lpSecurityDescriptor: sd,
                bInheritHandle: 0,
            },
        })
    }
}
impl Drop for Acl {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
        unsafe { LocalFree(self.sa.lpSecurityDescriptor) };
    }
}

fn current_sid_string() -> std::io::Result<String> {
    let mut token: HANDLE = null_mut();
    // SAFETY: standard token query for the current process.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut need = 0u32;
        GetTokenInformation(token, TokenUser, null_mut(), 0, &mut need);
        let mut buf = vec![0u8; need as usize];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), need, &mut need);
        CloseHandle(token);
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        // The buffer is bytes, so the struct is read without assuming alignment; the SID it points
        // to lives inside the same buffer, which outlives this use.
        let user: TOKEN_USER = std::ptr::read_unaligned(buf.as_ptr().cast());
        let mut s = null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut s) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut len = 0usize;
        while *s.add(len) != 0 {
            len += 1;
        }
        let out = String::from_utf16_lossy(std::slice::from_raw_parts(s, len));
        LocalFree(s.cast());
        Ok(out)
    }
}

pub struct Listener {
    name: Vec<u16>,
    acl: Acl,
    pending: Mutex<Option<Raw>>,
}

fn instance(name: &[u16], acl: &Acl, first: bool) -> std::io::Result<Raw> {
    let flags = PIPE_ACCESS_DUPLEX
        | if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
    // SAFETY: `name` is NUL terminated and the security attributes outlive the call.
    let h = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            flags,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            PIPE_UNLIMITED_INSTANCES,
            65_536,
            65_536,
            0,
            &acl.sa,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(std::io::Error::last_os_error());
    }
    Ok(Raw {
        h,
        closed: AtomicBool::new(false),
        timed_out: AtomicBool::new(false),
    })
}

impl Listener {
    /// The first instance is created with FILE_FLAG_FIRST_PIPE_INSTANCE, so a process that
    /// already owns this name makes the bind fail instead of receiving our clients.
    pub fn bind(dir: &Path) -> std::io::Result<Self> {
        let name = pipe_name(dir);
        let acl = Acl::for_current_user()?;
        let first = instance(&name, &acl, true)?;
        Ok(Self {
            name,
            acl,
            pending: Mutex::new(Some(first)),
        })
    }

    fn accept(&self) -> std::io::Result<Stream> {
        let ready = {
            let mut p = self
                .pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match p.take() {
                Some(r) => r,
                None => instance(&self.name, &self.acl, false)?,
            }
        };
        // SAFETY: a valid server-side pipe handle; blocks until a client connects.
        let ok = unsafe { ConnectNamedPipe(ready.h, null_mut()) };
        if ok == 0 {
            let code = u32::try_from(std::io::Error::last_os_error().raw_os_error().unwrap_or(0))
                .unwrap_or(0);
            if code != ERROR_PIPE_CONNECTED {
                *self
                    .pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(ready);
                return Err(std::io::Error::from_raw_os_error(
                    i32::try_from(code).unwrap_or(0),
                ));
            }
        }
        // The next client finds a fresh instance at once.
        let next = instance(&self.name, &self.acl, false)?;
        *self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(next);
        let h = ready.h;
        std::mem::forget(ready);
        Ok(Stream::new(h))
    }

    pub fn incoming(&self) -> impl Iterator<Item = std::io::Result<Stream>> + '_ {
        std::iter::repeat_with(|| self.accept())
    }
}

pub fn connect(dir: &Path) -> std::io::Result<Stream> {
    let name = pipe_name(dir);
    for _ in 0..50 {
        // SAFETY: `name` is NUL terminated. The client only identifies itself to the server
        // (no impersonation), and the pipe is opened for reading and writing.
        let h = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                null(),
                OPEN_EXISTING,
                SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE {
            return Ok(Stream::new(h));
        }
        let e = std::io::Error::last_os_error();
        match u32::try_from(e.raw_os_error().unwrap_or(0)).unwrap_or(0) {
            ERROR_PIPE_BUSY => {
                // SAFETY: waits for a free instance of the named pipe.
                unsafe { WaitNamedPipeW(name.as_ptr(), 200) };
            }
            ERROR_FILE_NOT_FOUND => return Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            _ => return Err(e),
        }
    }
    Err(std::io::Error::from(std::io::ErrorKind::TimedOut))
}

/// Creates `dir`. Under the user's profile it inherits an access list that names the user.
pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dir)
}

pub fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = fs::remove_file(path);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?
        .write_all(bytes)
}

pub fn random_bytes(n: usize) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0u8; n];
    // SAFETY: fills `b` with system random bytes.
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            b.as_mut_ptr(),
            u32::try_from(n).unwrap_or(0),
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(std::io::Error::other("no system random source"));
    }
    Ok(b)
}

/// There is no user id; the pipe's access list is what limits the peer.
pub fn current_uid() -> u32 {
    0
}

pub fn peer_uid(_s: &Stream) -> Option<u32> {
    Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_and_a_server_talk_over_the_pipe_and_a_closed_end_is_seen() {
        let dir = std::env::temp_dir().join(format!("jipc-win-{}", std::process::id()));
        let l = Listener::bind(&dir).unwrap();
        // A second server on the same name must not be allowed to take it over.
        assert!(Listener::bind(&dir).is_err());
        let t = std::thread::spawn(move || {
            let mut s = l.incoming().next().unwrap().unwrap();
            let mut b = [0u8; 5];
            s.read_exact(&mut b).unwrap();
            s.write_all(&b).unwrap();
            // Closing this end ends the client's read.
        });
        let mut c = connect(&dir).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        c.write_all(b"hello").unwrap();
        let mut b = [0u8; 5];
        c.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"hello");
        t.join().unwrap();
        assert_eq!(
            c.read(&mut b).unwrap(),
            0,
            "the closed end reads as end of stream"
        );
        // And a read with nothing to read times out instead of blocking.
        let l2 = Listener::bind(&dir.join("x")).unwrap();
        let _srv = std::thread::spawn(move || {
            let _keep = l2.incoming().next();
            std::thread::sleep(Duration::from_secs(2));
        });
        let mut c2 = connect(&dir.join("x")).unwrap();
        c2.set_read_timeout(Some(Duration::from_millis(100)))
            .unwrap();
        assert_eq!(
            c2.read(&mut b).unwrap_err().kind(),
            std::io::ErrorKind::TimedOut
        );
    }
}

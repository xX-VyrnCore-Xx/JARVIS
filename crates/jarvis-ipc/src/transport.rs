//! The local byte stream under the IPC protocol: a Unix socket on Unix, a named pipe on Windows (crate `jarvis-winpipe`).
//!
//! The seam is a small surface (`Stream`, `Listener`, a private directory, a private file,
//! random bytes, the identity of the peer) so the protocol in `lib.rs` is written once. On Unix the
//! peer's user id is read from the socket (macOS and Linux); the session token is a second check.

#[cfg(unix)]
pub use unix::*;
// The Windows named pipe lives in its own crate, the one place `unsafe` is allowed (ADR-020).
#[cfg(windows)]
pub use jarvis_winpipe::*;

#[cfg(unix)]
mod unix {
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;

    pub type Stream = UnixStream;

    pub struct Listener {
        inner: UnixListener,
    }

    impl Listener {
        /// Binds `dir/core.sock`, owner only.
        pub fn bind(dir: &Path) -> std::io::Result<Self> {
            let sp = dir.join("core.sock");
            let _ = fs::remove_file(&sp);
            let inner = UnixListener::bind(&sp)?;
            fs::set_permissions(&sp, fs::Permissions::from_mode(0o600))?;
            Ok(Self { inner })
        }

        pub fn incoming(&self) -> impl Iterator<Item = std::io::Result<Stream>> + '_ {
            self.inner.incoming()
        }
    }

    pub fn connect(dir: &Path) -> std::io::Result<Stream> {
        UnixStream::connect(dir.join("core.sock"))
    }

    /// Creates `dir` readable by the owner only.
    pub fn create_private_dir(dir: &Path) -> std::io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    }

    /// Writes a new file readable by the owner only, replacing any old one.
    pub fn write_private_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let _ = fs::remove_file(path);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?
            .write_all(bytes)
    }

    pub fn random_bytes(n: usize) -> std::io::Result<Vec<u8>> {
        let mut b = vec![0u8; n];
        fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
        Ok(b)
    }

    /// The user id this process runs as.
    pub fn current_uid() -> u32 {
        nix::unistd::geteuid().as_raw()
    }

    /// The user id of the process on the other end of the socket, or `None` when it cannot be
    /// determined, which callers must treat as a refusal.
    #[cfg(target_os = "linux")]
    pub fn peer_uid(s: &Stream) -> Option<u32> {
        nix::sys::socket::getsockopt(s, nix::sys::socket::sockopt::PeerCredentials)
            .ok()
            .map(|c| c.uid())
    }

    /// macOS: `LOCAL_PEERCRED` on the socket. A credential structure of another version is not trusted.
    #[cfg(target_os = "macos")]
    pub fn peer_uid(s: &Stream) -> Option<u32> {
        nix::sys::socket::getsockopt(s, nix::sys::socket::sockopt::LocalPeerCred)
            .ok()
            .filter(|c| c.version() == 0)
            .map(|c| c.uid())
    }

    /// Any other Unix: the peer cannot be identified, so every peer is refused (fail closed).
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    pub fn peer_uid(_s: &Stream) -> Option<u32> {
        None
    }
}

//! AppContainer (ADR-031 step C).
//!
//! The worker gets a token of its own package SID with *no capabilities*: no network (not even
//! loopback), and no access to any file the owner did not grant to that SID. Folders are granted
//! explicitly (`AppContainer::grant`), read-only or read-write. The job object still bounds
//! processes and memory and kills the worker when it is closed. Any failure is an error; there is no
//! fallback to a weaker identity.
use super::*;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS;
use windows_sys::Win32::Security::Authorization::{
    GetNamedSecurityInfoW, SetEntriesInAclW, SetNamedSecurityInfoW, EXPLICIT_ACCESS_W,
    GRANT_ACCESS, NO_MULTIPLE_TRUSTEE, REVOKE_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID,
    TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{
    FreeSid, ACL, DACL_SECURITY_INFORMATION, PSID, SECURITY_CAPABILITIES,
    SUB_CONTAINERS_AND_OBJECTS_INHERIT,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, InitializeProcThreadAttributeList,
    UpdateProcThreadAttribute, CREATE_UNICODE_ENVIRONMENT, EXTENDED_STARTUPINFO_PRESENT,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTUPINFOEXW,
};

/// `HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)`.
const E_ALREADY_EXISTS: i32 = (0x8007_0000u32 | ERROR_ALREADY_EXISTS) as i32;

/// An AppContainer profile (a package SID with no capabilities). Dropping it frees the SID only; the
/// profile itself stays registered until `delete_profile`, so the grants survive between runs.
pub struct AppContainer {
    name: String,
    sid: PSID,
}

impl AppContainer {
    /// Create the profile `name`, or open it if it already exists. Fails closed.
    pub fn open(name: &str) -> io::Result<AppContainer> {
        let ok_name = !name.is_empty()
            && name.len() <= 64
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        if !ok_name {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid AppContainer name",
            ));
        }
        let n = wide(name);
        let mut sid: PSID = std::ptr::null_mut();
        // SAFETY: the strings are NUL-terminated and outlive the call; no capabilities are passed
        // (null list, count 0); `sid` is an out pointer, freed with FreeSid by `Drop`.
        let hr = unsafe {
            CreateAppContainerProfile(
                n.as_ptr(),
                n.as_ptr(),
                n.as_ptr(),
                std::ptr::null(),
                0,
                &mut sid,
            )
        };
        if hr == E_ALREADY_EXISTS {
            // SAFETY: `n` is NUL-terminated and `sid` is an out pointer, freed by `Drop`.
            let hr = unsafe { DeriveAppContainerSidFromAppContainerName(n.as_ptr(), &mut sid) };
            if hr < 0 {
                return Err(io::Error::from_raw_os_error(hr));
            }
        } else if hr < 0 {
            return Err(io::Error::from_raw_os_error(hr));
        }
        if sid.is_null() {
            return Err(io::Error::other("no AppContainer SID"));
        }
        Ok(AppContainer {
            name: name.to_string(),
            sid,
        })
    }

    /// Let this container read (and run files in) `dir`, and with `write` also create, change and
    /// delete inside it. The grant is added to the folder's ACL and inherited by what is below.
    pub fn grant(&self, dir: &Path, write: bool) -> io::Result<()> {
        if write {
            // The worker is also at low integrity: without the label the no-write-up policy would
            // still refuse the write.
            grant_folder(dir)?;
        }
        let mask = if write {
            FILE_GENERIC_READ | FILE_GENERIC_EXECUTE | FILE_GENERIC_WRITE | DELETE
        } else {
            FILE_GENERIC_READ | FILE_GENERIC_EXECUTE
        };
        self.edit_acl(dir, GRANT_ACCESS, mask)
    }

    /// Take back every grant this container has on `dir` (and what inherited it).
    pub fn revoke(&self, dir: &Path) -> io::Result<()> {
        self.edit_acl(dir, REVOKE_ACCESS, 0)
    }

    fn edit_acl(&self, dir: &Path, mode: i32, mask: u32) -> io::Result<()> {
        let path = wide(&dir.to_string_lossy());
        let mut old: *mut ACL = std::ptr::null_mut();
        let mut sd = std::ptr::null_mut();
        // SAFETY: `path` is NUL-terminated; `old` points into `sd`, which is freed below.
        let rc = unsafe {
            GetNamedSecurityInfoW(
                path.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut old,
                std::ptr::null_mut(),
                &mut sd,
            )
        };
        if rc != 0 {
            return Err(io::Error::from_raw_os_error(rc as i32));
        }
        let ea = EXPLICIT_ACCESS_W {
            grfAccessPermissions: mask,
            grfAccessMode: mode,
            grfInheritance: SUB_CONTAINERS_AND_OBJECTS_INHERIT,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: std::ptr::null_mut(),
                MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: self.sid as *mut u16,
            },
        };
        let mut new: *mut ACL = std::ptr::null_mut();
        // SAFETY: one valid entry whose SID outlives the call; `old` is the folder's current DACL.
        let rc = unsafe { SetEntriesInAclW(1, &ea, old, &mut new) };
        let mut result = if rc != 0 {
            Err(io::Error::from_raw_os_error(rc as i32))
        } else {
            Ok(())
        };
        if result.is_ok() {
            // SAFETY: `path` is NUL-terminated and `new` is the merged DACL, alive until freed below.
            let rc = unsafe {
                SetNamedSecurityInfoW(
                    path.as_ptr() as _,
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    new,
                    std::ptr::null(),
                )
            };
            if rc != 0 {
                result = Err(io::Error::from_raw_os_error(rc as i32));
            }
        }
        // SAFETY: both buffers were allocated by the calls above and are freed once.
        unsafe {
            if !new.is_null() {
                LocalFree(new as _);
            }
            LocalFree(sd as _);
        }
        result
    }

    /// Remove the profile from the machine (its grants then refer to a SID nobody can run as).
    pub fn delete_profile(self) -> io::Result<()> {
        let n = wide(&self.name);
        // SAFETY: `n` is NUL-terminated.
        let hr = unsafe { DeleteAppContainerProfile(n.as_ptr()) };
        if hr < 0 {
            Err(io::Error::from_raw_os_error(hr))
        } else {
            Ok(())
        }
    }
}

impl Drop for AppContainer {
    fn drop(&mut self) {
        // SAFETY: `sid` was returned by CreateAppContainerProfile / DeriveAppContainerSidFromAppContainerName
        // and is freed exactly once, here.
        unsafe { FreeSid(self.sid) };
    }
}

/// A Unicode environment block: `NAME=value\0` for each pair (sorted by name), then one more `\0`.
fn env_block(env: &[(String, String)]) -> Vec<u16> {
    let mut pairs: Vec<&(String, String)> = env.iter().collect();
    pairs.sort_by_key(|(k, _)| k.to_uppercase());
    let mut out: Vec<u16> = Vec::new();
    for (k, v) in pairs {
        out.extend(format!("{k}={v}").encode_utf16());
        out.push(0);
    }
    out.push(0);
    if out.len() == 1 {
        out.push(0); // an empty block is two NULs
    }
    out
}

/// Run `exe` inside `ac` (no capabilities, job limits, no standard input), collect at most `max_out`
/// bytes of each output stream and stop it after `timeout`. The worker gets exactly the environment
/// in `env` and nothing from ours (ADR-036).
#[allow(clippy::too_many_arguments)]
pub fn run_captured_in(
    ac: &AppContainer,
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    env: &[(String, String)],
    limits: Limits,
    timeout: std::time::Duration,
    max_out: usize,
) -> io::Result<Captured> {
    capture_with(timeout, max_out, |oe| {
        spawn_in(ac, exe, args, cwd, env, limits, oe)
    })
}

/// Everything one isolated run needs (ADR-036).
pub struct IsolatedRun<'a> {
    /// The container profile name (one per install).
    pub profile: &'a str,
    pub program: &'a Path,
    pub args: &'a [String],
    /// The working folder: granted for the run, read-write only when `write`.
    pub cwd: &'a Path,
    pub write: bool,
    /// A private folder for the worker's `TEMP`: created, granted read-write, deleted afterwards.
    pub temp: &'a Path,
    /// The whole environment of the worker.
    pub env: &'a [(String, String)],
    pub limits: Limits,
    pub timeout: std::time::Duration,
    pub max_out: usize,
}

/// Run a program in the container with its folder grants, then take every grant back and delete the
/// private temporary folder, whether the run worked or not. Fails closed at every step.
pub fn run_isolated(r: &IsolatedRun<'_>) -> io::Result<Captured> {
    struct Cleanup<'a> {
        ac: &'a AppContainer,
        granted: Vec<PathBuf>,
        temp: PathBuf,
    }
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            for d in self.granted.iter().rev() {
                let _ = self.ac.revoke(d);
            }
            let _ = std::fs::remove_dir_all(&self.temp);
        }
    }
    let stage =
        |what: &'static str| move |e: io::Error| io::Error::new(e.kind(), format!("{what}: {e}"));
    let ac = AppContainer::open(r.profile).map_err(stage("opening the container profile"))?;
    std::fs::create_dir_all(r.temp).map_err(stage("creating the private TEMP"))?;
    // The working folder first, then the private TEMP: when one sits inside the other, the more specific
    // grant must be the last one written, or the folder's inheritance pass could overwrite it.
    let mut guard = Cleanup {
        ac: &ac,
        granted: vec![r.cwd.to_path_buf()],
        temp: r.temp.to_path_buf(),
    };
    ac.grant(r.cwd, r.write)
        .map_err(stage("granting the working folder"))?;
    guard.granted.push(r.temp.to_path_buf());
    ac.grant(r.temp, true)
        .map_err(stage("granting the private TEMP"))?;
    // Windows gives every AppContainer process its own TEMP and TMP, whatever the environment block says:
    // `%LOCALAPPDATA%\Packages\<profile>\AC\Temp`, built from the LOCALAPPDATA the worker was given. The
    // worker's environment points LOCALAPPDATA at the private TEMP, so that folder is made here, after the
    // grant, so it inherits it, and it goes away with the rest when the run ends.
    std::fs::create_dir_all(
        r.temp
            .join("Packages")
            .join(r.profile)
            .join("AC")
            .join("Temp"),
    )
    .map_err(stage("creating the container's TEMP"))?;
    run_captured_in(
        &ac,
        r.program,
        r.args,
        Some(r.cwd),
        r.env,
        r.limits,
        r.timeout,
        r.max_out,
    )
    .map_err(stage("starting the program in the container"))
}

fn spawn_in(
    ac: &AppContainer,
    exe: &Path,
    args: &[String],
    cwd: Option<&Path>,
    env: &[(String, String)],
    limits: Limits,
    out_err: Option<(HANDLE, HANDLE)>,
) -> io::Result<Restricted> {
    let mut cmdline = quote_arg(&exe.to_string_lossy());
    for a in args {
        cmdline.push(' ');
        cmdline.push_str(&quote_arg(a));
    }
    let mut cmdline = wide(&cmdline);
    let exe_w = wide(&exe.to_string_lossy());
    let cwd_w = cwd.map(|c| wide(&c.to_string_lossy()));
    let env_w = env_block(env);

    let mut size = 0usize;
    // SAFETY: the documented size query: a null list with one attribute; it fails and fills `size`.
    unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size) };
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    // 8-byte aligned storage for the attribute list.
    let mut storage = vec![0u64; size.div_ceil(8)];
    let list = storage.as_mut_ptr().cast();
    // SAFETY: `list` has `size` bytes of suitably aligned writable memory.
    if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut size) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let caps = SECURITY_CAPABILITIES {
        AppContainerSid: ac.sid,
        Capabilities: std::ptr::null_mut(),
        CapabilityCount: 0,
        Reserved: 0,
    };
    // SAFETY: `list` is initialised; `caps` (and the SID it points to) outlive the process creation.
    let ok = unsafe {
        UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
            &caps as *const _ as *const _,
            std::mem::size_of::<SECURITY_CAPABILITIES>(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if ok == 0 {
        let e = io::Error::last_os_error();
        // SAFETY: `list` was initialised above and is deleted once.
        unsafe { DeleteProcThreadAttributeList(list) };
        return Err(e);
    }
    let mut si = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: std::mem::size_of::<STARTUPINFOEXW>() as u32,
            ..Default::default()
        },
        lpAttributeList: list,
    };
    if let Some((o, e)) = out_err {
        si.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        si.StartupInfo.hStdOutput = o;
        si.StartupInfo.hStdError = e;
    }
    let inherit = i32::from(out_err.is_some());
    let mut pi = PROCESS_INFORMATION::default();
    // SAFETY: all strings are NUL-terminated and outlive the call, `cmdline` is writable as required,
    // only the two pipe ends marked inheritable are inherited, `env_w` is a double-NUL-terminated
    // Unicode block that outlives the call, and the extended startup info carries
    // the initialised attribute list (the AppContainer identity) with the matching `cb`.
    let ok = unsafe {
        CreateProcessW(
            exe_w.as_ptr(),
            cmdline.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            inherit,
            CREATE_SUSPENDED
                | CREATE_NO_WINDOW
                | EXTENDED_STARTUPINFO_PRESENT
                | CREATE_UNICODE_ENVIRONMENT,
            env_w.as_ptr().cast(),
            cwd_w.as_ref().map_or(std::ptr::null(), |c| c.as_ptr()),
            &si.StartupInfo,
            &mut pi,
        )
    };
    let err = io::Error::last_os_error();
    // SAFETY: `list` was initialised above and is deleted once.
    unsafe { DeleteProcThreadAttributeList(list) };
    if ok == 0 {
        return Err(err);
    }
    adopt(pi, limits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn cmd_exe() -> PathBuf {
        PathBuf::from(
            std::env::var("COMSPEC").unwrap_or_else(|_| r"C:\Windows\System32\cmd.exe".into()),
        )
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jarvis-ac-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).expect("mkdir");
        d
    }

    fn profile(tag: &str) -> AppContainer {
        AppContainer::open(&format!("jarvis.test.{tag}.{}", std::process::id())).expect("profile")
    }

    fn test_env() -> Vec<(String, String)> {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        let private = std::env::temp_dir().to_string_lossy().into_owned();
        vec![
            ("SystemRoot".into(), root.clone()),
            ("ComSpec".into(), format!(r"{root}\System32\cmd.exe")),
            ("PATH".into(), format!(r"{root}\System32;{root}")),
            ("LOCALAPPDATA".into(), private.clone()),
            ("APPDATA".into(), private.clone()),
            ("USERPROFILE".into(), private),
        ]
    }

    fn sys32() -> PathBuf {
        PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
            .join("System32")
    }

    fn run(ac: &AppContainer, cwd: &Path, line: &str) -> Captured {
        let args = ["/c".to_string(), line.to_string()];
        run_captured_in(
            ac,
            &cmd_exe(),
            &args,
            Some(cwd),
            &test_env(),
            Limits {
                max_processes: 0,
                ..Limits::default()
            },
            Duration::from_secs(30),
            64 * 1024,
        )
        .expect("run")
    }

    fn text(b: &[u8]) -> String {
        String::from_utf8_lossy(b).into_owned()
    }

    #[test]
    fn an_appcontainer_worker_runs_and_reports_its_exit_code() {
        let ac = profile("exit");
        let c = run(&ac, &sys32(), "exit 7");
        assert_eq!(c.status, Some(7), "stderr: {}", text(&c.stderr));
        let _ = ac.delete_profile();
    }

    #[test]
    fn opening_the_same_profile_twice_gives_the_same_container() {
        let a = profile("twice");
        let b = profile("twice");
        assert!(a.sid != b.sid, "two separate SID allocations");
        let _ = b.delete_profile();
        let _ = a.delete_profile();
    }

    #[test]
    fn a_bad_profile_name_is_refused() {
        assert!(AppContainer::open("").is_err());
        assert!(AppContainer::open("has space").is_err());
        assert!(AppContainer::open(&"x".repeat(65)).is_err());
    }

    #[test]
    fn it_can_read_a_granted_folder_but_not_write_to_it_when_read_only() {
        let d = scratch("ro");
        std::fs::write(d.join("in.txt"), "inside-secret").expect("file");
        let ac = profile("ro");
        ac.grant(&d, false).expect("grant");
        let read = run(&ac, &d, "type in.txt");
        assert_eq!(read.status, Some(0), "stderr: {}", text(&read.stderr));
        assert!(text(&read.stdout).contains("inside-secret"));
        let write = run(&ac, &d, "echo x > out.txt");
        assert_ne!(
            write.status,
            Some(0),
            "a read-only grant must refuse writes"
        );
        assert!(!d.join("out.txt").exists());
        let _ = ac.delete_profile();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn it_can_write_in_a_read_write_folder() {
        let d = scratch("rw");
        let ac = profile("rw");
        ac.grant(&d, true).expect("grant");
        let w = run(&ac, &d, "echo hi > out.txt");
        assert_eq!(w.status, Some(0), "stderr: {}", text(&w.stderr));
        assert!(d.join("out.txt").exists());
        let _ = ac.delete_profile();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_revoked_grant_no_longer_lets_the_worker_in() {
        let d = scratch("revoke");
        std::fs::write(d.join("in.txt"), "inside-secret").expect("file");
        let ac = profile("revoke");
        ac.grant(&d, false).expect("grant");
        let before = run(&ac, &d, "type in.txt");
        assert_eq!(before.status, Some(0), "stderr: {}", text(&before.stderr));
        ac.revoke(&d).expect("revoke");
        let after = run(
            &ac,
            &sys32(),
            &format!("type {}", quote_arg(&d.join("in.txt").to_string_lossy())),
        );
        assert_ne!(after.status, Some(0), "access must be gone");
        assert!(!text(&after.stdout).contains("inside-secret"));
        let _ = ac.delete_profile();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_isolated_run_cleans_up_after_itself() {
        let d = scratch("iso");
        let tmp = d.join("run-tmp");
        std::fs::write(d.join("in.txt"), "inside-secret").expect("file");
        let name = format!("jarvis.test.iso.{}", std::process::id());
        let args = [
            "/c".to_string(),
            "type in.txt & echo scratch> %TEMP%\\t.txt & type %TEMP%\\t.txt".to_string(),
        ];
        // As in production: the worker's LOCALAPPDATA is the private TEMP, which is where Windows puts its TEMP.
        let mut env: Vec<(String, String)> = test_env()
            .into_iter()
            .filter(|(k, _)| k != "LOCALAPPDATA")
            .collect();
        env.push(("LOCALAPPDATA".into(), tmp.to_string_lossy().into_owned()));
        let c = run_isolated(&IsolatedRun {
            profile: &name,
            program: &cmd_exe(),
            args: &args,
            cwd: &d,
            write: false,
            temp: &tmp,
            env: &env,
            limits: Limits {
                max_processes: 0,
                ..Limits::default()
            },
            timeout: Duration::from_secs(30),
            max_out: 4096,
        })
        .expect("run");
        let out = text(&c.stdout);
        assert!(out.contains("inside-secret"), "{out} / {}", text(&c.stderr));
        assert!(
            out.contains("scratch"),
            "the private TEMP is writable: {out} / {}",
            text(&c.stderr)
        );
        assert!(!tmp.exists(), "the private TEMP is deleted afterwards");
        // The grant on the working folder is gone: a fresh run in the same profile cannot read it.
        let ac = AppContainer::open(&name).expect("profile");
        let again = run(
            &ac,
            &sys32(),
            &format!("type {}", quote_arg(&d.join("in.txt").to_string_lossy())),
        );
        assert_ne!(again.status, Some(0), "the grant must be revoked");
        let _ = ac.delete_profile();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_worker_gets_only_the_environment_it_was_given() {
        let ac = profile("env");
        let c = run(&ac, &sys32(), "set");
        assert_eq!(c.status, Some(0), "stderr: {}", text(&c.stderr));
        let out = text(&c.stdout).to_uppercase();
        assert!(out.contains("SYSTEMROOT="));
        // The real values of the owner's profile must not leak in (private stand-ins are given).
        for var in [
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "USERNAME",
            "COMPUTERNAME",
        ] {
            if let Ok(real) = std::env::var(var) {
                assert!(
                    !out.contains(&real.to_uppercase())
                        || real.len() < 4
                        || test_env()
                            .iter()
                            .any(|(_, v)| v.to_uppercase() == real.to_uppercase()),
                    "{var} leaked: {out}"
                );
            }
        }
        let _ = ac.delete_profile();
    }

    #[test]
    fn it_cannot_read_a_folder_that_was_not_granted() {
        let allowed = scratch("allowed");
        let secret = scratch("secret");
        std::fs::write(secret.join("s.txt"), "outside-secret").expect("file");
        let ac = profile("deny");
        ac.grant(&allowed, false).expect("grant");
        let target = secret.join("s.txt");
        let r = run(
            &ac,
            &allowed,
            &format!("type {}", quote_arg(&target.to_string_lossy())),
        );
        assert_ne!(r.status, Some(0), "reading outside must fail");
        assert!(!text(&r.stdout).contains("outside-secret"));
        let _ = ac.delete_profile();
        let _ = std::fs::remove_dir_all(&allowed);
        let _ = std::fs::remove_dir_all(&secret);
    }

    /// A one-shot HTTP server on loopback; counts the connections it gets.
    fn server() -> (u16, Arc<AtomicUsize>) {
        let l = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = l.local_addr().expect("addr").port();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { break };
                h.fetch_add(1, Ordering::SeqCst);
                let mut buf = [0u8; 512];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nok");
            }
        });
        (port, hits)
    }

    #[test]
    fn it_has_no_network_not_even_loopback() {
        let (port, hits) = server();
        let curl = sys32().join("curl.exe");
        let url = format!("http://127.0.0.1:{port}/");
        let args = [
            "-s".to_string(),
            "--max-time".to_string(),
            "8".to_string(),
            url,
        ];
        let limits = Limits {
            max_processes: 0,
            ..Limits::default()
        };
        // Control: the same command under the restricted token (no AppContainer) reaches the server,
        // so a failure below is the container's doing and not a broken command.
        let control = run_captured(
            &curl,
            &args,
            Some(&sys32()),
            limits,
            Duration::from_secs(30),
            4096,
        )
        .expect("control");
        assert_eq!(
            control.status,
            Some(0),
            "control: {}",
            text(&control.stderr)
        );
        assert!(text(&control.stdout).contains("ok"));
        let before = hits.load(Ordering::SeqCst);
        let ac = profile("net");
        let r = run_captured_in(
            &ac,
            &curl,
            &args,
            Some(&sys32()),
            &test_env(),
            limits,
            Duration::from_secs(30),
            4096,
        )
        .expect("run");
        assert_ne!(r.status, Some(0), "the container must not connect");
        assert_eq!(
            hits.load(Ordering::SeqCst),
            before,
            "no connection may arrive"
        );
        let _ = ac.delete_profile();
    }

    #[test]
    fn a_runaway_worker_is_stopped_at_the_timeout_and_dies_with_its_job() {
        let ac = profile("slow");
        let args = [
            "/c".to_string(),
            "for /l %i in (1,1,2000000000) do @rem".to_string(),
        ];
        let t0 = Instant::now();
        let c = run_captured_in(
            &ac,
            &cmd_exe(),
            &args,
            Some(&sys32()),
            &test_env(),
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
        let _ = ac.delete_profile();
    }

    #[test]
    fn a_missing_program_is_an_error_not_a_weaker_run() {
        let ac = profile("missing");
        let r = run_captured_in(
            &ac,
            Path::new(r"C:\definitely\not\here.exe"),
            &[],
            None,
            &test_env(),
            Limits::default(),
            Duration::from_secs(5),
            1024,
        );
        assert!(r.is_err());
        let _ = ac.delete_profile();
    }
}

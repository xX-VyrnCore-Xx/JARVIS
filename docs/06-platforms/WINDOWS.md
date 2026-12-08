# Windows build

Status: **the unsigned Windows x64 installer preview is published in v0.4.12 and its install/uninstall lifecycle passed the tagged `windows-latest` build and smoke test (run 47843981118). It has not been tested by the owner on a real Windows machine.** Windows worker execution remains fail-closed until AppContainer network restrictions are implemented (ADR-031).

The v0.4.12 installer adds NSIS wizard branding and an interactive, default-No prompt to remove `%APPDATA%\JARVIS`; silent uninstall continues to preserve user data. Run 47843981118 built the release installer and passed the silent install/uninstall smoke test. The interactive Yes/No prompt has not been exercised.

## What is checked on Windows
- The interface (React, Vite, Vitest): typecheck and tests run on `windows-latest`.
- The portable crates, `jarvis-core` compilation, named-pipe IPC, the key store, and the confined-run fail-closed path. Run 47800188659 completed successfully; its `jarvis-core` runtime test step is still explicitly `continue-on-error`, so consult its test output before treating the whole core suite as passing.

## Done so far
- `jarvis-privacy` no longer needs the macOS Keychain crate on other platforms: `KeychainStore` and its tests are macOS only, and elsewhere `UnavailableKeyStore` refuses every call (no key is ever kept in a file). The crate and its tests now also build and pass on Linux. The redacting log is owner-only (0600) on Unix; on Windows it keeps the folder's rules until a Windows ACL step is added.
- The NSIS installer uses an explicit per-user install (no administrator rights), the project's `.ico` for setup and uninstall, and closes the current user's JARVIS desktop process tree before removing app files. Silent uninstall leaves `%APPDATA%\JARVIS` user data untouched. The desktop shell and worker launch Windows child processes without creating console windows. Install/uninstall on a real Windows account still needs owner verification.
- The v0.4.12 installer refinement adds NSIS header/sidebar artwork and an explicit opt-in to remove `%APPDATA%\JARVIS`; the default and silent paths preserve data. Run 47843981118 built the 4.92 MiB installer and passed its silent lifecycle smoke test. Interactive Yes/No behavior remains unverified.
- The installer smoke test installs silently, checks both icons and the desktop GUI subsystem, launches the app, uninstalls it while it is running, and verifies that the app stops and a sentinel under `%APPDATA%` survives. The v0.4.12 tagged build passed this test; it does not replace a real Windows user-account test.

## Decision made: one crate may use `unsafe` ([ADR-020](../09-decisions/ADR-020.md))
The owner chose a named pipe limited to the current user. The Win32 pipe calls need `unsafe`, so they live in the single crate `jarvis-winpipe`, the only exception to the workspace rule `unsafe_code = "forbid"`; each `unsafe` block carries a `// SAFETY:` comment that clippy enforces. Type-checked and linted from Linux; tested only by the Windows CI job (`cargo test -p jarvis-winpipe -p jarvis-ipc`).

## Also done: the seam
`jarvis-ipc` now has a small transport layer (`transport.rs`: stream, listener, private directory and file, random bytes, peer identity). Behavior on macOS is unchanged. As a side effect the peer's user id is also read on Linux, so the IPC crate's seven tests run and pass on Linux.

## Also done: `jarvis-core` compiles on Windows
The Windows CI job compiles the library, `jarvisd` and all `jarvis-core` test targets. It also runs the core tests, but that step is currently `continue-on-error`; Windows test failures must be reviewed before claiming full core test compatibility. Tests that require Unix signals, launchd or Seatbelt remain platform-specific. Windows CI also exercises the Credential Manager, named-pipe IPC, and the confined-run fail-closed path. A graceful stop path for the desktop shell remains a known gap.

## Also done: Windows key store ([ADR-021](../09-decisions/ADR-021.md))
`CredentialStore` keeps each key as a generic credential of the current user in the Windows Credential Manager (target `<service>/<id>`, 2560 bytes at most), behind the existing `KeyStore` trait. The three Win32 calls live in `jarvis_winpipe::cred`, the crate already allowed `unsafe`. Type-checked and linted from Linux; its round-trip tests run only in the Windows CI job.

## Known gaps found by running the core tests on Windows (CI, informational)
- The `jarvis-core` test step is non-gating. In run 47800188659 six test targets had 16 failures. Fourteen of them (`approvals` 2, `security` 1, `screen` 2, `workers` 9) need the macOS sandbox, the Swift helpers or Unix tools (`/bin/cat`, `/bin/rm`, `pgrep`); on Windows the sandbox is refused by design (ADR-031), so these tests are now marked `#[cfg(not(windows))]` and still run, and gate, on macOS. The remaining real failure, `recovery` (quarantine after repeated worker kills did not finish in time), is still open: its assertion now prints the incident count and task states so the next Windows run shows the cause. `streams` was a timing flake, made robust in 0.4.9.
- **`jarvisd --exit-with-parent` on Windows ([ADR-022](../09-decisions/ADR-022.md)):** the daemon now holds a handle to its parent process (found from a process snapshot) and stops when it ends; if it cannot watch the parent it refuses to start with the flag. The handle logic is tested on Windows CI; the end-to-end test (`parent.rs`) is still Unix only because it uses a shell.
- **No graceful stop signal:** the daemon handles Ctrl+C only; `SIGTERM` does not exist. The desktop shell (`apps/desktop/src-tauri/src/main.rs`) still calls `/bin/kill`, so it needs a Windows stop path (for example a stop request over the owner channel).
- The tests that need these (`parent.rs`, the SIGTERM test in `runtime.rs`) are Unix only; the other signal-based tests use `taskkill` on Windows.

## Blockers, from the code (not yet measured on Windows)
| Blocker | Where | Replacement |
|---|---|---|
| Unix sockets for the owner channel | `jarvis-ipc` and `jarvis-core` (replaced; named-pipe tests pass in CI; the core runtime test step remains non-gating) | Named pipe with the same envelope, still local-only and authenticated |
| Worker isolation | `jarvis-security/src/sandbox.rs` | Job object and restricted-token building block exists, but untrusted execution stays disabled until AppContainer can restrict network access (ADR-031) |
| launchd service | `jarvis-core/src/launchd.rs`, `jarvisd service` | Per-user scheduled task or service |
| `/usr/bin/open`, `say`, thermal helper | `google.rs`, `speech.rs`, `jarvis-host` | `start` for the browser (still restricted to accounts.google.com), SAPI for speech, a Windows power query |
| Owner-only filesystem ACLs and `std::os::unix` | `jarvis-privacy/src/log.rs`, `jarvis-check` | Windows ACLs for owner-only files and directories |
| Swift native helpers | `native/JarvisNative` | Not needed until capture and microphone are ported |

## Order of work (each step small and tested)
1. **Checked:** the interface, portable crates, `jarvis-core` compilation, IPC, key store and fail-closed isolation path pass the latest Windows CI run. The core runtime test step remains non-gating.
2. **Built and smoke-tested:** the unsigned per-user NSIS installer; code signing remains an owner decision because it requires a certificate.
3. **Still needed:** AppContainer network restrictions before enabling untrusted workers or tools on Windows; a graceful desktop stop path; and an owner-run install/launch/uninstall check on a real Windows account.

CI evidence shows these checks build and run on `windows-latest`; it does not establish full Windows feature parity or replace testing on the owner's machine.

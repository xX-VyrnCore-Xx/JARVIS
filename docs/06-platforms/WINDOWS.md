# Windows build

Status: **an unsigned installer preview is built by CI from 0.4.0 (ADR-030); never run by this project on a real Windows machine.** This page lists what blocks one and the order in which to remove the blockers. Owner request of 2026-12-05: "start creating the Windows build".

## What is already portable (checked by the `windows` job in `ci.yml`, which does not gate merges)
- The interface (React, Vite, Vitest): typecheck and tests run on `windows-latest`.
- The portable crates: contracts, config, store, memory, knowledge, tools, workflow, gateway, governance, agents, learning, devices. They are checked with `cargo check`. The job is informational until it has been green; its first result decides the list.

## Done so far
- `jarvis-privacy` no longer needs the macOS Keychain crate on other platforms: `KeychainStore` and its tests are macOS only, and elsewhere `UnavailableKeyStore` refuses every call (no key is ever kept in a file). The crate and its tests now also build and pass on Linux. The redacting log is owner-only (0600) on Unix; on Windows it keeps the folder's rules until a Windows ACL step is added.
- The NSIS preview uses an explicit per-user install (no administrator rights), the project's `.ico` for setup and uninstall, and closes the current user's JARVIS desktop process tree before removing app files. It leaves `%APPDATA%\JARVIS` user data untouched. The desktop shell and worker launch Windows child processes without creating console windows. These changes are built in CI; install/uninstall on a real Windows account still needs owner verification.

## Decision made: one crate may use `unsafe` ([ADR-020](../09-decisions/ADR-020.md))
The owner chose a named pipe limited to the current user. The Win32 pipe calls need `unsafe`, so they live in the single crate `jarvis-winpipe`, the only exception to the workspace rule `unsafe_code = "forbid"`; each `unsafe` block carries a `// SAFETY:` comment that clippy enforces. Type-checked and linted from Linux; tested only by the Windows CI job (`cargo test -p jarvis-winpipe -p jarvis-ipc`).

## Also done: the seam
`jarvis-ipc` now has a small transport layer (`transport.rs`: stream, listener, private directory and file, random bytes, peer identity). Behavior on macOS is unchanged. As a side effect the peer's user id is also read on Linux, so the IPC crate's seven tests run and pass on Linux.

## Also done: `jarvis-core` type-checks for Windows
The library, the `jarvisd` daemon and every test of `jarvis-core` now compile for the Windows target. What changed: owner-only files and folders go through `jarvis_ipc::private_fs` (Unix modes on macOS and Linux, the folder's rules on Windows for now); the daemon takes its key store from `default_store` (on Windows the Credential Manager, see below), asks for the parent process and the stop signal through two small helpers; the Seatbelt sandbox tests (`plugin_sandbox.rs`) and the launchd tests (`launchd.rs`) are Unix only, as are the few tests that use file modes, Unix sockets or a shell worker. **Compiling is not running:** none of these tests has run on Windows, and the daemon cannot yet start a worker there (no sandbox) or hold a key (no Credential Manager). Checked locally for `x86_64-pc-windows-gnu` and, as an informational step, by the `windows` job (`cargo check -p jarvis-core --all-targets`).

## Also done: Windows key store ([ADR-021](../09-decisions/ADR-021.md))
`CredentialStore` keeps each key as a generic credential of the current user in the Windows Credential Manager (target `<service>/<id>`, 2560 bytes at most), behind the existing `KeyStore` trait. The three Win32 calls live in `jarvis_winpipe::cred`, the crate already allowed `unsafe`. Type-checked and linted from Linux; its round-trip tests run only in the Windows CI job.

## Known gaps found by running the core tests on Windows (CI, informational)
- **`jarvisd --exit-with-parent` on Windows ([ADR-022](../09-decisions/ADR-022.md)):** the daemon now holds a handle to its parent process (found from a process snapshot) and stops when it ends; if it cannot watch the parent it refuses to start with the flag. The handle logic is tested on Windows CI; the end-to-end test (`parent.rs`) is still Unix only because it uses a shell.
- **No graceful stop signal:** the daemon handles Ctrl+C only; `SIGTERM` does not exist. The desktop shell (`apps/desktop/src-tauri/src/main.rs`) still calls `/bin/kill`, so it needs a Windows stop path (for example a stop request over the owner channel).
- The tests that need these (`parent.rs`, the SIGTERM test in `runtime.rs`) are Unix only; the other signal-based tests use `taskkill` on Windows.

## Blockers, from the code (not yet measured on Windows)
| Blocker | Where | Replacement |
|---|---|---|
| Unix sockets for the owner channel | `jarvis-ipc` and `jarvis-core` (done; named pipe tested on Windows CI, core only compiled) | Named pipe with the same envelope, still local-only and authenticated |
| Seatbelt sandbox for the worker | `jarvis-security/src/sandbox.rs` | Windows job object plus restricted token (a separate design and approval: security) |
| macOS Keychain for keys (Windows: Credential Manager, ADR-021, tested on Windows CI) | `jarvis-privacy/src/keystore.rs` | Windows Credential Manager behind the same `KeyStore` trait |
| launchd service | `jarvis-core/src/launchd.rs`, `jarvisd service` | Per-user scheduled task or service |
| `/usr/bin/open`, `say`, thermal helper | `google.rs`, `speech.rs`, `jarvis-host` | `start` for the browser (still restricted to accounts.google.com), SAPI for speech, a Windows power query |
| File modes and `std::os::unix` | `jarvis-privacy/src/log.rs`, `jarvis-check` | Windows ACLs for the owner-only files |
| Swift native helpers | `native/JarvisNative` | Not needed until capture and microphone are ported |

## Order of work (each step small and tested)
1. Make the `windows` job green: the interface and the portable crates.
2. Put the platform calls behind traits already present (`KeyStore`, the opener, the notifier) and add Windows implementations; compile `jarvis-core` on Windows with the macOS-only parts disabled.
3. Named-pipe IPC with the same authentication and tests.
4. Tauri bundle for Windows (`msi` or `nsis`), unsigned preview first; signing needs a certificate and is the owner's decision (cost).
5. Worker isolation on Windows: design and owner approval before any code.

Nothing here is claimed to work on Windows until a run on Windows shows it.

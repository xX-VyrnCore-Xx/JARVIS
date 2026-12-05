# Windows build

Status: **started, nothing installable yet.** There is no Windows installer. This page lists what blocks one and the order in which to remove the blockers. Owner request of 2026-12-05: "start creating the Windows build".

## What is already portable (checked by the `windows` job in `ci.yml`, which does not gate merges)
- The interface (React, Vite, Vitest): typecheck and tests run on `windows-latest`.
- The portable crates: contracts, config, store, memory, knowledge, tools, workflow, gateway, governance, agents, learning, devices. They are checked with `cargo check`. The job is informational until it has been green; its first result decides the list.

## Done so far
- `jarvis-privacy` no longer needs the macOS Keychain crate on other platforms: `KeychainStore` and its tests are macOS only, and elsewhere `UnavailableKeyStore` refuses every call (no key is ever kept in a file). The crate and its tests now also build and pass on Linux. The redacting log is owner-only (0600) on Unix; on Windows it keeps the folder's rules until a Windows ACL step is added.

## Decision waiting for the owner: unsafe code for the Windows pipe
The owner chose a named pipe limited to the current user. A draft was written and type-checked, then stopped, because the workspace sets `unsafe_code = "forbid"` and the Win32 pipe calls (create with an access list, peek, read, write, cancel) need `unsafe`. Options: (A) one small crate for the Windows pipe where `unsafe` is allowed, with a safety comment per block and tests on the Windows CI job; (B) tokio's safe named pipe, which means an async rewrite and a weaker default access list (everyone can read); (C) a local TCP port with the token only, which is an exposure change and needs its own approval. Nothing weakens the rule until the owner picks.

## Also done: the seam
`jarvis-ipc` now has a small transport layer (`transport.rs`: stream, listener, private directory and file, random bytes, peer identity). Behavior on macOS is unchanged. As a side effect the peer's user id is also read on Linux, so the IPC crate's seven tests run and pass on Linux.

## Blockers, from the code (not yet measured on Windows)
| Blocker | Where | Replacement |
|---|---|---|
| Unix sockets for the owner channel | `jarvis-ipc`, `jarvis-core` (lib, recovery, capture) | Named pipe with the same envelope, still local-only and authenticated |
| Seatbelt sandbox for the worker | `jarvis-security/src/sandbox.rs` | Windows job object plus restricted token (a separate design and approval: security) |
| macOS Keychain for keys | `jarvis-privacy/src/keystore.rs` (`security-framework`) | Windows Credential Manager behind the same `KeyStore` trait |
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

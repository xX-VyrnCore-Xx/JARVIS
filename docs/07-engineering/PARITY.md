# Platform parity ledger (retired)

> **Retired on 2026-12-09 ([ADR-034](../09-decisions/ADR-034.md)):** there is one supported platform, so nothing needs to be handed from one side to the other. Rows about macOS are closed as not applicable; the Windows items below stay as open work and are tracked in [WINDOWS_AGENT_PLAN.md](../08-planning/WINDOWS_AGENT_PLAN.md). The text is kept for history.

One person works on the macOS client, another on the Windows client; the core (`jarvis-core`, gateway, IPC, contracts) and the React interface are **shared**, so a change there reaches both automatically. This file lists the changes that **do not** reach both automatically: a part that lives in a platform's own files and has to be done, or checked, by the other side. See [PLATFORM_TEAMS.md](PLATFORM_TEAMS.md) for who owns what.

## The rule
When you change something and the other platform is not covered by it, add **one row** to "Open" in the same pull request. When the other side has done it (or checked it on a real machine), they move the row to "Done" with the pull request that did it. Do not delete rows.

A row is needed when:
- the change has a part inside one platform's own files (`native/`, `jarvis-winpipe`, `jarvis-winsandbox`, `cfg(target_os = ...)` code, `scripts/build*.sh`, installer settings, the Tauri shell where it differs by platform), **or**
- it works through an operating-system feature that was only exercised on one platform, **or**
- a shared feature is switched off or does nothing on the other platform.

No row is needed when the change is only in shared code that behaves the same on both (most core and interface changes). Say so in the pull request instead.

Columns: **Since** = the release it appeared in · **What** = the feature and what is missing · **Side that did it** · **Other side must** = the concrete work, in one sentence · **Where** = the files or functions to look at.

## Open
| Since | What | Side that did it | Other side must | Where |
|---|---|---|---|---|
| 0.4.21 | Opening a link from an answer (confirmed by the owner). The core checks the address and hands it to the browser | macOS (`/usr/bin/open`) | Windows: check on a real machine that `rundll32.exe url.dll,FileProtocolHandler` opens https links in the default browser (written, never run on Windows) | `crates/jarvis-core/src/link.rs` `open_in_browser` |
| 0.4.x | "Open the release page" in Control Center does nothing on Windows (the core calls `open` only on macOS) | macOS | Windows: implement the opener (the code in `link.rs` can be reused) | `crates/jarvis-core/src/update.rs` `update_open` |
| 0.4.16 | Native notifications through the Tauri notification plugin (no `osascript`) | macOS | Windows: check on a real machine that a banner appears when an approval is waiting, and that the permission prompt behaves | `apps/desktop/src-tauri/src/main.rs` (notification plugin) |
| – | Quarantine in `recovery` fails on Windows (known) | – | Windows: fix | `crates/jarvis-core` recovery code |
| – | Quitting the app on Windows also stops the core (known) | – | Windows: decide whether the core should outlive the window, as on macOS | `apps/desktop/src-tauri/src/main.rs` |
| – | AppContainer isolation (ADR-031 step C) not done | – | Windows: continue | `crates/jarvis-winsandbox` |
| – | Windows installer is unsigned (code-signing decision pending) | – | Owner decision, then Windows side | `scripts/build-windows.sh` |

## Done
| Since | What | Side that did it | Pull request |
|---|---|---|---|
| 0.4.20 | Windows checks in their own workflow `ci-windows.yml`; installer settings moved out of the shared `tauri.conf.json` | macOS | [#41](https://github.com/xX-VyrnCore-Xx/JARVIS/pull/41) |

## Not a row (shared, reaches both)
Answers drawn as Markdown, the Open-link dialog, the conversation workspace, the model orchestrator and per-model Test connection are core or interface changes: both platforms get them from the same code. Only their operating-system parts appear above.

## How this is kept honest
- Each row names the files to look at, so the other side can start without asking.
- "Checked on a real machine" is the only thing that moves an operating-system row to Done: a green CI build is not enough, because CI cannot press a button in the installed app.
- The owner reads this file when choosing what to do next.

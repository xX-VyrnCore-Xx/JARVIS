# Working on macOS and Windows separately (historical)

> **Superseded on 2026-12-09 by [ADR-034](../09-decisions/ADR-034.md):** Windows is the only supported client. The macOS client is archived in the branch `archive/macos-0.4.21` and removed from `main` (files in this slice; the macOS-only parts of the Rust crates follow). What remains of macOS is `mac-preview.yml`, an interface-only build for looking at the graphics. The page below describes the earlier two-person split and is kept for history.

One repository, two people: one works on the macOS client, another on the Windows client, and neither needs to touch the other's files for ordinary work. This page is the map. It changes no behaviour of the app.

## Who owns what
| Area | macOS side | Windows side | Shared (both must agree) |
|---|---|---|---|
| Native code | `native/` (Swift helpers), macOS parts of `jarvis-core` (launchd, Keychain, sandbox-exec), `jarvis-security` macOS sandbox | `crates/jarvis-winpipe`, `crates/jarvis-winsandbox`, Windows parts of `jarvis-security` and `jarvis-privacy` | `jarvis-core` logic, `jarvis-gateway`, `jarvis-ipc`, contracts |
| Packaging | `scripts/build.sh`, `scripts/ci-sign.sh`, `scripts/make-dmg*`, `.github/workflows/release.yml` | `scripts/build-windows.sh`, `scripts/tests/windows-*`, `assets/windows/`, `apps/desktop/src-tauri/nsis-hooks.nsh`, `.github/workflows/windows-*.yml` | `apps/desktop/src-tauri/tauri.conf.json`, `Cargo.toml` versions |
| CI | `.github/workflows/mac-preview.yml` (interface-only preview, gates nothing) | `.github/workflows/ci.yml` (the gate: Windows tests plus Linux repository checks; it also starts a release), `.github/workflows/windows-release.yml` | `.github/workflows/auto-tag.yml` |
| Docs | `docs/BUILD.md`-style macOS notes in `docs/07-engineering/BUILD.md` | `docs/06-platforms/WINDOWS.md` | everything else |
| Interface (React) | – | – | `apps/desktop/src/` is one interface for both |

`.github/CODEOWNERS` encodes this table so reviews are requested from the right person.

## Rules
1. Windows is the product (ADR-034). `ci` is the gate: a `windows` job and a Linux `portable` job. macOS has no gate; its code is being archived (slice 2).
2. A change to a shared file (core logic, gateway, interface, versions, `tauri.conf.json`) is reviewed by both. If it must behave differently per platform, put the difference behind `#[cfg(windows)]` / `#[cfg(target_os = "macos")]` in the platform's own file, not in the shared one.
3. `ci` gates merges and starts the release (`auto-tag` publishes the Windows installer when the version is new). The `installer` job on pull requests is informational. (Old rule, replaced on 2026-12-09: macOS gated and Windows was informational, until the Windows side said they are ready to gate.)
4. Releases stay one version number: the macOS dmg and the Windows installer are attached to the same `v<version>` tag, each built by its own workflow.
5. When a change leaves a part for the other platform, add a row to [PARITY.md](PARITY.md) in the same pull request; the other side reads that file to know what to implement or check.
6. Nothing here lets one side weaken the other's safety controls: the Windows fail-closed isolation (ADR-031) and the macOS sandbox stay as they are.

## What was separated now
- The Windows checks moved from a job of `ci` into their own workflow `ci-windows.yml`; `ci` keeps only the macOS gate (its name is unchanged, because `auto-tag` waits for it).
- The Windows installer settings were removed from the shared `tauri.conf.json`; `scripts/build-windows.sh` already passes them on its own command line.
- `.github/CODEOWNERS` and this page.
- Windows reviewer in CODEOWNERS: `u3200323320-crypto` (handle given by the owner on 2026-12-09; not verified here, GitHub warns in the file view if the account cannot be a code owner).

## Not separated (and why)
- The interface and the core are one codebase for both platforms by design; splitting them would duplicate every fix. Platform differences live in the platform crates and scripts above.
- The desktop shell (`apps/desktop/src-tauri/src/main.rs`) is shared; its few platform branches are `cfg` blocks. Moving them into per-platform modules is possible later, but the shell builds only in CI, so it is better done by the people who can try both installers.

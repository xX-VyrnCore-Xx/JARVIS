# Releases

Every build so far is an **unsigned, not notarized preview**. The project's own release gate marks such a build "Do not distribute as a release" (`UNSIGNED.txt`), so a preview is published only as a GitHub **pre-release**, first as a draft that the owner reviews and then published on the owner's instruction, and it is never presented as a finished release. A real release needs the owner's signing key (D8, [SECURITY-004](../05-security/SECURITY.md)): see [BUILD.md](BUILD.md).

## Preview 0.0.1 (macOS, Apple silicon)

Built on 2026-12-02 from source commit `d96eb5d` (M4 slice S3) with `JARVIS_PACKAGE_ALL=1 scripts/build.sh`. The checks the script ran: dependency gate, CycloneDX SBOM, secret scan of the release directory (PASS), manifest, verification (PASS) and the evaluation gate against the committed baseline (PASS). The full local gate `scripts/check.sh` passed on the same commit.

| File | What it is |
|---|---|
| `JARVIS-macos-aarch64.app.zip` | the desktop app (Tauri shell and React interface), 11.6 MiB unpacked; ad-hoc signed by the linker only |
| `jarvisd` | the core daemon (`jarvisd --data DIR --worker PATH --ipc DIR`, `jarvisd service print\|install\|uninstall\|status`) |
| `jarvis-worker`, `jarvis-swift-worker` | the stub worker and the Swift reference worker the core can supervise |
| `jarvis-thermal` | the Swift helper that reads the real thermal state (`--thermal-helper`) |
| `jarvis` | the command line (`jarvis version`, `jarvis eval-run`) |
| `sbom.json`, `SHA256SUMS`, `RELEASE`, `UNSIGNED.txt` | the dependency list, the file hashes, the version and the unsigned notice |

Checked by running them: the binaries are arm64 Mach-O files; `jarvis-thermal` printed `nominal`; `jarvisd` started with the release worker, printed `READY` and exited 0 on SIGTERM. The desktop app was built and inspected but **not opened** in this session (no display run: UX-001 stays `partial`).

### What this preview is not
- **Not signed or notarized.** macOS will refuse to open the downloaded app. Verify `SHA256SUMS` against the files first; only if you trust the source, remove the quarantine flag with `xattr -dr com.apple.quarantine JARVIS.app` (this turns off a protection for that one app).
- **Not feature complete.** There is no real language model, speech recognizer, wake word or voice (decisions D1, D4, D10 to D12 are open): the interface and the core run on stand-ins. Voice, microphone and screen capture are tested only on synthetic input, and no capture permission has ever been granted on a real machine.
- **Not a Windows build.** The core uses Unix sockets, the Seatbelt sandbox, launchd and the macOS Keychain, none of which exist on Windows; the specification places Windows packaging at M9, with native adapters (named pipes, a Windows sandbox, Credential Manager). Building it now would produce something that cannot run, so no Windows artifact exists.
- **Not an update channel.** The signed-update path (`jarvis-check update`) is tested but nothing has been published to update from.

### How to publish it
Published as the pre-release [preview-0.0.1](https://github.com/xX-VyrnCore-Xx/JARVIS/releases/tag/preview-0.0.1) on 2026-12-02 on the owner's instruction (tag at commit `d96eb5d`; the tag does not match `v*`, so the signing workflow did not run). To make a real signed release instead: add the secret `JARVIS_SIGNING_KEY` and the variable `JARVIS_TRUST_PUBLIC_KEY`, then push a `vX.Y.Z` tag; `release.yml` signs and uploads. Notarization needs an Apple Developer ID, which the project does not have.

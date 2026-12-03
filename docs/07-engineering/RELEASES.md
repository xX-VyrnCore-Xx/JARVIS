# Releases

**One installation file per release.** A release is a single disk image, `JARVIS-<version>-macos-arm64.dmg`, plus `SHA256SUMS` (and `SHA256SUMS.sig` once builds are signed). Everything the app needs, including the core, its workers, the thermal helper and the dependency list, is inside the app, so there is nothing else to download or install. Releases that were published as many loose files (preview 0.0.1) are superseded.

Every build so far is an **unsigned, not notarized preview**. The project's own release gate marks such a build "Do not distribute as a release" (`UNSIGNED.txt`), so a preview is published only as a GitHub **pre-release**, never as a finished release. A real release needs the owner's signing key (D8, [SECURITY-004](../05-security/SECURITY.md)): see [BUILD.md](BUILD.md).

## Preview 0.0.2 (macOS, Apple silicon): the single installer

Built on 2026-12-02 with `JARVIS_PACKAGE_ALL=1 scripts/build.sh` (see the commit named on the release page). The checks the script ran: dependency gate, CycloneDX SBOM (also inside the app), secret scan of the release directory, manifest, verification and the evaluation gate against the committed baseline; the full local gate `scripts/check.sh` passed on the same tree.

**What the image holds** (5.9 MB): `JARVIS.app`, a shortcut to Applications and a short "READ ME FIRST" text. Inside the app, next to its own executable: `jarvisd` (the core), `jarvis-worker`, `jarvis-swift-worker`, `jarvis-thermal`; and `Contents/Resources/sbom.json`.

**How it works.** Drag `JARVIS.app` to Applications. When it opens, the app starts its bundled core (`jarvisd --exit-with-parent`, data in `~/Library/Application Support/JARVIS`) unless a core already answers on the socket, and the core stops when the app does. This was checked by installing from the mounted image into a scratch home directory: the app started the core and a worker, and killing the app with SIGKILL left no process behind. To keep the core running in the background instead, an owner action: `/Applications/JARVIS.app/Contents/MacOS/jarvisd service install --yes`.

### What this preview is not
- **Not signed or notarized.** macOS will refuse to open the downloaded app. Check the image against `SHA256SUMS`; only if you trust the source, remove the quarantine flag with `xattr -dr com.apple.quarantine /Applications/JARVIS.app` (this turns off a protection for that one app).
- **Not feature complete.** There is no real language model, speech recognizer, wake word or neural voice (decisions D1, D4, D10, D11 are open): the interface and the core run on stand-ins and the system voice. Voice input, the microphone and screen capture are tested only on synthetic input, and no capture permission has ever been granted on a real machine.
- **Window not driven by a person.** The installed app was launched and its core confirmed running, but nobody used the window in a display session (UX-001 stays `partial`).
- **Not a Windows build.** The core uses Unix sockets, the Seatbelt sandbox, launchd and the macOS Keychain, none of which exist on Windows; the specification places Windows packaging at M9, with native adapters (named pipes, a Windows sandbox, Credential Manager). Building it now would produce something that cannot run, so no Windows installer exists.
- **Not an update channel.** The signed-update path (`jarvis-check update`) is tested but nothing has been published to update from.

### Making a signed release
Add the secret `JARVIS_SIGNING_KEY` and the variable `JARVIS_TRUST_PUBLIC_KEY`, then push a `vX.Y.Z` tag; `release.yml` signs and uploads. Notarization needs an Apple Developer ID, which the project does not have. Until then the workflow's output should be checked to contain exactly one `.dmg`.

## After 0.0.2
The installer built from the final M4 tree (menu bar, push-to-talk shortcut, screen helper, captions and conversation turns) is 6.2 MB and was smoke-tested (the app starts its core, a kill leaves nothing running), but it is **not published**: publishing is the owner's decision.

## Earlier previews
- **Preview 0.0.1** (tag `preview-0.0.1`, commit `d96eb5d`): the same software as ten loose files. Superseded by 0.0.2; its files were removed from the release page.

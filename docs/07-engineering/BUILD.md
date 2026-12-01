# Build and verify (M0)

Requirements: macOS arm64, `uv` 0.13.10, `pnpm` 12.25.1, Node 26, Python >=3.12 (versions used for M0 evidence), rustup (toolchain 1.99.1 is auto-installed from `rust-toolchain.toml`). All builds use `--locked`; `Cargo.lock` is authoritative.

```bash
scripts/check.sh            # fmt, clippy -D warnings, tests, registry/links/secrets/ADR gates
scripts/build.sh            # release build -> dist/ with SHA256SUMS and UNSIGNED.txt
scripts/install-hooks.sh    # enable pre-commit gate (repo-local)
cargo run -q -p jarvis-check -- secrets --history   # scan git history before any publication
cargo run -q -p jarvis-check -- milestone M0        # M0 close gate
./dist/jarvis demo [--offline]                       # conversation / supervised task / capability report
cargo run -q -p jarvis-check -- update dist /tmp/inst  # verified update (rejects tampered artifacts)
```

The core runtime (`crates/jarvis-core`) builds `jarvisd` (daemon: `jarvisd --data DIR --worker PATH --ipc DIR`), a stub `jarvis-worker` and `jarvis-ui-stub`; `launchd::plist` generates a user-agent definition but nothing installs or loads it. The local core IPC lives in `crates/jarvis-ipc` (Unix socket in a 0700 directory; tests use temp dirs). The sandbox (`jarvis-security::sandbox`) uses macOS Seatbelt through `/usr/bin/sandbox-exec` (deprecated by Apple but available); it refuses to run if its self-test fails. Releases: `jarvis-check keygen <file>` creates an Ed25519 release key (0600, outside the repository; `.key` and `.keychain-db` files are rejected by the secret gate). `JARVIS_SIGNING_KEY_FILE=<file> JARVIS_TRUST_PUBLIC_KEY=<pub> scripts/build.sh` produces a signed release with `SHA256SUMS.sig`, `RELEASE` and a CycloneDX `sbom.json`; without a key the build is marked UNSIGNED. `jarvis-check update NEW INSTALL --trust <pub>` quarantines, verifies, refuses rollbacks and keeps `<install>.prev`. `jarvis-check deps` and `sbom` check and describe the locked dependencies. Encrypted backups use `recovery::backup_encrypted` with a key from the key store (Keychain via `KeychainStore`). Backup and restore are library functions (`recovery::backup_with_manifest`, `recovery::restore`); there is no CLI yet and backups are not encrypted. Artifacts from M0 are unsigned and not notarized. `ADR.lock` changes need owner approval (`jarvis-check adr-lock`). Lockfiles: `Cargo.lock`, `services/cognition/uv.lock`, `apps/desktop/pnpm-lock.yaml`; install only with `--locked` / `--frozen-lockfile`. Smoke-validated: Swift package (`native/JarvisNative`), React + Vite build and Tauri CLI (`apps/desktop`). The Tauri app itself arrives in M3.

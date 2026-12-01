# Build and verify (M0)

Requirements: macOS arm64, rustup (toolchain 1.99.1 is auto-installed from `rust-toolchain.toml`). All builds use `--locked`; `Cargo.lock` is authoritative.

```bash
scripts/check.sh            # fmt, clippy -D warnings, tests, registry/links/secrets/ADR gates
scripts/build.sh            # release build -> dist/ with SHA256SUMS and UNSIGNED.txt
scripts/install-hooks.sh    # enable pre-commit gate (repo-local)
cargo run -q -p jarvis-check -- secrets --history   # scan git history before any publication
cargo run -q -p jarvis-check -- milestone M0        # M0 close gate
```

Artifacts from M0 are unsigned and not notarized. `ADR.lock` changes need owner approval (`jarvis-check adr-lock`). Python (uv) and UI (pnpm) toolchains are not yet validated.

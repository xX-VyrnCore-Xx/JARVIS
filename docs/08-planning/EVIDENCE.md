# M0 evidence log

Environment: macOS arm64 (Darwin 27.2.0), rustc/cargo 1.99.1 pinned by `rust-toolchain.toml`, 2026-12-01. No network services, paid APIs or real data used; fixtures are synthetic temp dirs created by tests. Commands below were actually run; the registry cites this file by test ID.

## Commands run
uv 0.13.10 and pnpm 12.25.1 installed via Homebrew with owner approval; Python 3.15.2, Node 26.14.0.

| Command | Result |
|---|---|
| `scripts/check.sh` (fmt --check, clippy -D warnings, test, `jarvis-check all`) | pass (exit 0); 29 tests passed (18 jarvis-check, 5 jarvis-config, 2 jarvis-contracts, 4 jarvis-platform); registry/links/secrets/adr PASS |
| `scripts/build.sh` | pass; `jarvis 0.0.1 UNSIGNED (M0 foundation, macos-aarch64)`; SHA256SUMS + UNSIGNED.txt written and verified |
| same, in an empty dir populated from `git ls-files -co --exclude-standard` | pass (clean-checkout build) |
| `jarvis-check verify <copy with 1 appended byte>` | FAIL as intended: `jarvis: hash mismatch (tampered)` |
| `scripts/build.sh` after adding release-dir secret scan | pass (exit 0), `PASS secrets (release dir)` |
| `jarvis-check secrets --history` | PASS (2 commits at time of run) |
| `jarvis capability macos core-host` / `linux desktop-client` / `web desktop-client` | `available` / `CAPABILITY_UNAVAILABLE: … no official Linux client …` / `… no official web client …` (trace ids included) |
| `jarvis config-check config/default.toml` and `config/profiles/macos-16gb.toml` | `config OK` (exit 0) |
| `jarvis-check milestone M0` | FAIL as intended while any M0 requirement is not `implemented` (see Gaps) |

## Per-test evidence
| Test ID | Evidence (test names are in `cargo test --workspace`) |
|---|---|
| TEST-REQUIREMENTS-001 | `registry::tests::test_requirements_001_*`, `real_repository_registry_is_consistent`: unique IDs, one owner heading each, acceptance text, backlog mapping |
| TEST-SCOPE-001 | `jarvis-platform` `matrix_excludes_linux_and_web`, `macos_core_is_supported`; CLI capability runs above |
| TEST-SCOPE-002 | `jarvis-platform` `unsupported_reports_capability_unavailable_with_explanation`; CLI run above shows code, explanation and trace id |
| TEST-TECH-STACK-001 | Partial: Rust (`scripts/build.sh`), Python via uv (`services/cognition` unittest `test_tech_stack_001_python_toolchain`) and Node/pnpm (`apps/desktop` `tsc --noEmit`) and Swift 6.4.2 (`native/JarvisNative` `swift test`, `testTechStack001SwiftToolchain`) validated on macOS arm64. Tauri 2, React, MLX/llama.cpp, Whisper not validated |
| TEST-TECH-STACK-002 | `Cargo.lock`, `services/cognition/uv.lock`, `apps/desktop/pnpm-lock.yaml` exist; all checked via `--locked`/`--frozen-lockfile` in `scripts/check.sh`; steps in `docs/07-engineering/BUILD.md`. Xcode/Gradle deferred to their milestones |
| TEST-DEVELOPMENT-001 | `scripts/build.sh` and `scripts/check.sh` from clean-checkout copy; documented in `docs/07-engineering/BUILD.md` |
| TEST-DEVELOPMENT-002 | `secrets::tests::test_development_002_*`, `links::tests::test_development_002_*`; gates wired into `scripts/hooks/pre-commit` (enable with `scripts/install-hooks.sh`) and `.github/workflows/ci.yml` (CI not yet run remotely) |
| TEST-TESTING-001 | Partial: missing requirement mapping fails (`test_testing_001_missing_backlog_mapping_fails`); config contract rejection tests. No protobuf/IPC contracts exist yet |
| TEST-BUILD-RELEASE-001 | Clean-checkout build above; `test_build_release_001_unsigned_marker_required`; binary prints UNSIGNED |
| TEST-BUILD-RELEASE-002 | Partial: `test_build_release_002_tamper_rejected_original_still_verifies`. No updater exists; only manifest verification |
| TEST-BUILD-RELEASE-003 | `secrets --history` PASS; `secrets::tests::test_build_release_003_release_contents_scanned`; `scripts/build.sh` runs `secrets --dir dist` before manifesting (exit 0). Caveat: custom scanner covers high-signal token shapes only; gitleaks not installed |
| TEST-ROADMAP-001 | `registry::tests::test_roadmap_001_milestone_blocked_until_implemented`; `jarvis-check milestone M0` |
| TEST-ACCEPTANCE-CRITERIA-001 | `test_acceptance_001_*`: status without evidence, or evidence not citing the test ID, fails |
| TEST-DECISIONS-001 | `adr::tests::test_decisions_001_*`: edit/downgrade/new-unlocked accepted ADR all fail; `docs/09-decisions/ADR.lock` |

## Gaps (not claimed)
TEST-VISION-001/002, TEST-REQUIREMENTS-002, TEST-TESTING-002 depend on later milestones (see ADR-009). TEST-BUILD-RELEASE-002, TEST-TECH-STACK-001 and TEST-TESTING-001 are partial as noted. Baseline docs still say "implementation not started"; not rewritten.

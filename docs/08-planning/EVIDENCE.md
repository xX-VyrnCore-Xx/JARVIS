# M0 evidence log

Environment: macOS arm64 (Darwin 27.2.0), rustc/cargo 1.99.1 (pinned), uv 0.13.10, pnpm 12.25.1, Node 26.14.0, Python 3.15.2, Swift 6.4.2, 2026-12-01. No paid APIs, real models or real data; fixtures are synthetic. Commands below were actually run. Scope decisions and caveats: [ADR-009](../09-decisions/ADR-009.md).

## Commands run
| Command | Result |
|---|---|
| `scripts/check.sh` (fmt --check, clippy -D warnings, cargo test, `jarvis-check all`, uv unittest, pnpm typecheck, `swift test`, vite build, `tauri --version`) | exit 0; Rust: 23 jarvis-check, 7 companion, 5 config, 3 contracts, 4 platform tests passed |
| `scripts/build.sh` | exit 0: release build, `PASS secrets (release dir)`, SHA256SUMS + UNSIGNED.txt, `PASS verify`, `PASS eval gate`, `jarvis 0.0.1 UNSIGNED (M0 foundation, macos-aarch64)` |
| `scripts/build.sh` from an empty dir populated by `git ls-files -co --exclude-standard` (earlier slice) | exit 0 (clean checkout) |
| `jarvis demo` (online) | conversation as `JARVIS`, `context=0 → 2 → 4` across two provider switches; task pending with `executions=0`, then approved: `3 words`; capabilities all Available |
| `sandbox-exec -p '(version 1)(allow default)(deny network*)' ./dist/jarvis demo --offline` | local conversation, local task and supervised approval work; cloud provider returns `CAPABILITY_UNAVAILABLE … host is offline (trace …)`; capabilities report `Unavailable`. Sanity: the same sandbox makes `curl https://example.com` fail (exit 6) while unsandboxed curl returns HTTP 200. Caveat: the `--offline` flag is passed explicitly; the binary does not auto-detect connectivity |
| `jarvis-check update dist <inst>` twice | applied; previous version kept at `<inst>.prev`, both verify |
| `jarvis-check update <copy with 1 appended byte> <inst>` | exit 1, `hash mismatch (tampered)`; `<inst>` still passes `verify` and is unchanged |
| `jarvis-check eval evals/baseline.csv <candidate with identity_retention 0.5>` | exit 1, `regression 1.0000 -> 0.5000 exceeds threshold 0.01` |
| delete a code from `protocols/error-codes.v1.txt`, `cargo test -p jarvis-contracts` (then restored) | `test_testing_001_error_codes_match_golden_contract` FAILED as intended |
| `jarvis-check secrets --history` | PASS |
| `jarvis-check milestone M0` | PASS: all 18 M0 requirements `implemented` |

## Per-test evidence
| Test ID | Evidence |
|---|---|
| TEST-VISION-001 | `jarvis-companion` `test_vision_001_provider_switch_keeps_identity_and_context`; eval metrics `identity_retention`, `context_retention`. Mock providers only (ADR-009) |
| TEST-VISION-002 | `test_vision_002_supervised_task_requires_approval_and_runs_once`, `test_vision_002_denied_task_never_executes`, `test_vision_002_identity_has_no_provider_specific_fields`; `jarvis demo` |
| TEST-REQUIREMENTS-001 | `registry::tests::test_requirements_001_*`, `real_repository_registry_is_consistent` |
| TEST-REQUIREMENTS-002 | `test_requirements_002_offline_local_works_and_unavailable_reported`; `sandbox-exec` network-denied demo above |
| TEST-SCOPE-001 | `jarvis-platform` `matrix_excludes_linux_and_web`, `macos_core_is_supported` |
| TEST-SCOPE-002 | `unsupported_reports_capability_unavailable_with_explanation`; CLI `jarvis capability linux desktop-client` |
| TEST-TECH-STACK-001 | Build/smoke on macOS arm64 for Rust (`scripts/build.sh`), Python/uv (`test_tech_stack_001_python_toolchain`), Swift (`testTechStack001SwiftToolchain`), Node/pnpm + React + Vite (`tsc --noEmit`, `vite build`), Tauri CLI 2.13.0. Not validated by design: Tauri app runtime, MLX/llama.cpp, Whisper, TTS, wake word (ADR-009) |
| TEST-TECH-STACK-002 | `Cargo.lock`, `services/cognition/uv.lock`, `apps/desktop/pnpm-lock.yaml`; `--locked`/`--frozen-lockfile`; [BUILD.md](../07-engineering/BUILD.md). Xcode/Gradle packaging deferred to their milestones |
| TEST-DEVELOPMENT-001 | `scripts/build.sh`, `scripts/check.sh`, clean-checkout build |
| TEST-DEVELOPMENT-002 | `secrets::tests::test_development_002_*`, `links::tests::test_development_002_*`; pre-commit hook (`scripts/install-hooks.sh`) and `.github/workflows/ci.yml` |
| TEST-TESTING-001 | `test_testing_001_missing_backlog_mapping_fails`; `test_testing_001_error_codes_match_golden_contract` (breaking the golden contract fails). Protobuf/IPC contracts: M1 |
| TEST-TESTING-002 | `eval::tests::test_testing_002_*`; `scripts/build.sh` runs `jarvis-check eval` against `evals/baseline.csv`; regression run above exits 1 |
| TEST-BUILD-RELEASE-001 | clean-checkout build; `test_build_release_001_unsigned_marker_required`; binary printed UNSIGNED (in M1 S7 the banner was replaced: signing status now lives in the signed release manifest and the UNSIGNED.txt marker) |
| TEST-BUILD-RELEASE-002 | `update::tests::test_build_release_002_*` and the update runs above. Integrity only; no signature (ADR-009) |
| TEST-BUILD-RELEASE-003 | `secrets --history` PASS; `test_build_release_003_release_contents_scanned`; `build.sh` scans `dist/`. Custom scanner covers high-signal token shapes only; gitleaks not installed |
| TEST-ROADMAP-001 | `test_roadmap_001_milestone_blocked_until_implemented`; `jarvis-check milestone M0` |
| TEST-ACCEPTANCE-CRITERIA-001 | `test_acceptance_001_*` |
| TEST-DECISIONS-001 | `adr::tests::test_decisions_001_*`; `docs/09-decisions/ADR.lock` |

## Remaining caveats
Remote CI: run 46616581664 (M0 commit) passed all steps on macos-latest. Mock providers, local file-based updater and simulated offline flag are the M0-scale versions of the acceptance tests; their real counterparts are M1/M2 work. Baseline docs still say "implementation not started". The owner confirms M0 was accepted before this review; see the development roadmap.

## Packaging UX follow-up (2026-12-07)
| Command/check | Result |
|---|---|
| `swift build -c release --product jarvis-uninstaller && swift test` | exit 0; 5 Swift tests passed, including uninstall target paths |
| `scripts/check.sh` | exit 0; UI 181/181, Swift 5/5, and the repository's configured checks passed; `jarvis-check milestone M0` passed |
| `JARVIS_PACKAGE_ALL=1 scripts/build.sh` | exit 0 after motion changes; built the latest UI into the macOS app and generated the DMG; dependency, secret, manifest, verification, and evaluation gates passed |
| Read-only DMG inspection; `plutil -lint` and `codesign --verify --deep --strict` for both app bundles | DMG contains JARVIS.app, Uninstall JARVIS.app, Applications link, and setup instructions; both Info.plists and ad-hoc signatures validated |
| Windows NSIS build (`windows-installer` run 47827938175, commit `0ac9960`) | Built the 4.92 MiB installer with the updated UI and passed silent install/uninstall, process shutdown, icon, GUI subsystem, and `%APPDATA%` preservation smoke checks. Interactive Yes/No prompt remains untested |
| Interactive Windows data-removal prompt | Not manually exercised; the smoke test covers only silent uninstall and data preservation |
| macOS uninstaller GUI and data-removal selection | Not manually exercised; automated tests cover target paths, not the live Finder/Trash interaction |

The generated preview is unsigned and does not replace or modify published v0.4.11. The Finder mounting command emitted Apple's deprecation warning for `hdiutil attach`; inspection succeeded.

#!/usr/bin/env bash
# Local quality gate (REQ-TESTING-001, REQ-DEVELOPMENT-002). Fails on the first problem.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo run -q --locked -p jarvis-check -- all
for t in scripts/tests/*.sh; do "$t"; done
(cd services/cognition && PYTHONPATH=src uv run --locked python -m unittest discover -s tests)
(cd apps/desktop && pnpm install --frozen-lockfile >/dev/null && pnpm run typecheck && pnpm run test)
(cd native/JarvisNative && swift test)
(cd apps/desktop && pnpm run build >/dev/null && pnpm run tauri-version)
# The desktop shell is its own workspace (and needs the built front end): its tests and lint run here too.
(cd apps/desktop/src-tauri && cargo test --locked -q && cargo clippy --locked --all-targets -- -D warnings)

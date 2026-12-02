#!/usr/bin/env bash
# Benchmark on the real host and compare with the profile budgets (REQ-PERFORMANCE-002).
# Not part of check.sh or CI: results depend on the machine, so run it on the reference hardware.
set -euo pipefail
cd "$(dirname "$0")/.."
PROFILE=${1:-config/profiles/macos-16gb.toml}
cargo build -q --release --locked -p jarvis-bench -p jarvis-core
mkdir -p target
./target/release/jarvis-bench --worker ./target/release/jarvis-worker --profile "$PROFILE" --tasks 300 --seconds 6 --out target/bench-report.txt
cargo run -q --locked -p jarvis-check -- perf target/bench-report.txt "$PROFILE"

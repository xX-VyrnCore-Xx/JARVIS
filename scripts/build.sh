#!/usr/bin/env bash
# Reproducible local build (REQ-BUILD-RELEASE-001). Produces an UNSIGNED, unnotarized artifact in dist/.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked -p jarvis-cli
rm -rf dist && mkdir dist
cp target/release/jarvis dist/jarvis
cargo run -q --locked -p jarvis-check -- secrets --dir dist
cargo run -q --locked -p jarvis-check -- manifest dist
cargo run -q --locked -p jarvis-check -- verify dist
# Release gate: candidate must not regress against the committed baseline (REQ-TESTING-002).
./dist/jarvis eval-run > target/candidate.csv
cargo run -q --locked -p jarvis-check -- eval evals/baseline.csv target/candidate.csv --threshold 0.01
./dist/jarvis version

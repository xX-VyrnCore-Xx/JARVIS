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
./dist/jarvis version

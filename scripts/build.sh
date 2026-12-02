#!/usr/bin/env bash
# Reproducible local build (REQ-BUILD-RELEASE-001). Produces an UNSIGNED, unnotarized artifact in dist/.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked -p jarvis-cli
# The desktop shell is a separate Cargo workspace (large webview dependency tree): lint it here.
(cd apps/desktop/src-tauri && cargo clippy --locked -- -D warnings)
rm -rf dist && mkdir dist
cp target/release/jarvis dist/jarvis
if [ "${JARVIS_PACKAGE_ALL:-0}" = "1" ]; then
  # Full package (macOS, Apple silicon): daemon, workers, thermal helper and the desktop app bundle.
  # Same pipeline below: SBOM, secret scan, manifest, verification. Still UNSIGNED without a key.
  cargo build --release --locked -p jarvis-core
  (cd native/JarvisNative && swift build -c release --product jarvis-thermal --product jarvis-swift-worker)
  (cd apps/desktop && pnpm install --frozen-lockfile \
    && pnpm tauri build --ci --config '{"bundle":{"active":true,"targets":["app"],"icon":["icons/icon.png"]}}')
  cp target/release/jarvisd target/release/jarvis-worker dist/
  cp native/JarvisNative/.build/release/jarvis-thermal native/JarvisNative/.build/release/jarvis-swift-worker dist/
  ditto -c -k --keepParent apps/desktop/src-tauri/target/release/bundle/macos/JARVIS.app dist/JARVIS-macos-aarch64.app.zip
fi
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
cargo run -q --locked -p jarvis-check -- deps
cargo run -q --locked -p jarvis-check -- sbom --version "$VERSION" > dist/sbom.json
cargo run -q --locked -p jarvis-check -- secrets --dir dist
if [ -n "${JARVIS_SIGNING_KEY_FILE:-}" ]; then
  # Signed release: the key file is outside the repository and must be 0600.
  cargo run -q --locked -p jarvis-check -- manifest dist --version "$VERSION" --key "$JARVIS_SIGNING_KEY_FILE"
  cargo run -q --locked -p jarvis-check -- verify dist --trust "$JARVIS_TRUST_PUBLIC_KEY"
else
  cargo run -q --locked -p jarvis-check -- manifest dist --version "$VERSION"
  cargo run -q --locked -p jarvis-check -- verify dist
fi
# Release gate: candidate must not regress against the committed baseline (REQ-TESTING-002).
./dist/jarvis eval-run > target/candidate.csv
cargo run -q --locked -p jarvis-check -- eval evals/baseline.csv target/candidate.csv --threshold 0.01
./dist/jarvis version

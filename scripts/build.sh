#!/usr/bin/env bash
# Reproducible local build (REQ-BUILD-RELEASE-001). Produces an UNSIGNED, unnotarized artifact in dist/.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked -p jarvis-cli
# The shell embeds the built front end (`frontendDist`), so it must exist before the shell is compiled
# or linted; a clean checkout (CI) has no `dist` yet.
(cd apps/desktop && pnpm install --frozen-lockfile >/dev/null && pnpm run build >/dev/null)
# The desktop shell is a separate Cargo workspace (large webview dependency tree): lint it here.
(cd apps/desktop/src-tauri && cargo clippy --locked -- -D warnings)
rm -rf dist && mkdir dist
# The command line is part of the plain build; the installer carries only what the app needs.
[ "${JARVIS_PACKAGE_ALL:-0}" = "1" ] || cp target/release/jarvis dist/jarvis
if [ "${JARVIS_PACKAGE_ALL:-0}" = "1" ]; then
  # One installation file (macOS, Apple silicon): a disk image holding JARVIS.app, with the core, its
  # workers and native helpers inside the app, so there is nothing else to install. The app starts
  # its bundled core by itself. Same pipeline below: SBOM, secret scan, manifest, verification.
  # Still UNSIGNED without a key.
  cargo build --release --locked -p jarvis-core
  # One call per product: with several --product flags the CI runner's SwiftPM built only the last one.
  (cd native/JarvisNative && for p in jarvis-thermal jarvis-swift-worker jarvis-screen jarvis-wake jarvis-mic; do swift build -c release --product "$p"; done)
  (cd apps/desktop && pnpm install --frozen-lockfile \
    && pnpm tauri build --ci --config '{"bundle":{"active":true,"targets":["app"],"icon":["icons/32x32.png","icons/128x128.png","icons/128x128@2x.png","icons/icon.icns","icons/icon.png"]}}')
  VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
  APP=apps/desktop/src-tauri/target/release/bundle/macos/JARVIS.app
  for b in jarvisd jarvis-worker; do cp target/release/$b "$APP/Contents/MacOS/$b"; done
  for b in jarvis-thermal jarvis-swift-worker jarvis-screen jarvis-wake jarvis-mic; do cp native/JarvisNative/.build/release/$b "$APP/Contents/MacOS/$b"; done
  cargo run -q --locked -p jarvis-check -- sbom --version "$VERSION" > "$APP/Contents/Resources/sbom.json"
  # Adding files invalidates the bundle's signature: sign it again (ad hoc, no identity).
  codesign --force --deep --sign - "$APP"
  STAGE=$(mktemp -d)
  cp -R "$APP" "$STAGE/JARVIS.app"
  ln -s /Applications "$STAGE/Applications"
  cat > "$STAGE/READ ME FIRST.txt" <<TXT
JARVIS $VERSION preview (macOS, Apple silicon). UNSIGNED and NOT notarized.

1. Drag JARVIS.app onto Applications.
2. macOS will refuse to open it the first time because it is not signed. If you trust this download
   (check its SHA-256 against SHA256SUMS on the release page), run once in Terminal:
       xattr -dr com.apple.quarantine /Applications/JARVIS.app
   This switches off a macOS protection for this one app.
3. Open JARVIS. It starts its own core (data in ~/Library/Application Support/JARVIS) and stops it when
   you quit. To keep the core running in the background, run in Terminal:
       /Applications/JARVIS.app/Contents/MacOS/jarvisd service install --yes

Speech recognition uses the optional Whisper.cpp model, which you can install from the Control Center
after approving its verified download. Microphone capture starts only while you hold the push-to-talk
shortcut and after microphone permission is granted.
TXT
  rm -f dist/*.dmg
  scripts/make-dmg.sh "$STAGE" "dist/JARVIS-$VERSION-macos-arm64.dmg" "JARVIS $VERSION"
  rm -rf "$STAGE"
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
./target/release/jarvis eval-run > target/candidate.csv
cargo run -q --locked -p jarvis-check -- eval evals/baseline.csv target/candidate.csv --threshold 0.01
./target/release/jarvis version

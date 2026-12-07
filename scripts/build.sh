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
  (cd native/JarvisNative && for p in jarvis-thermal jarvis-swift-worker jarvis-screen jarvis-wake jarvis-mic jarvis-uninstaller; do swift build -c release --product "$p"; done)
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
  UNINSTALLER="$STAGE/Uninstall JARVIS.app"
  mkdir -p "$UNINSTALLER/Contents/MacOS" "$UNINSTALLER/Contents/Resources"
  cp native/JarvisNative/.build/release/jarvis-uninstaller "$UNINSTALLER/Contents/MacOS/"
  cp apps/desktop/src-tauri/icons/icon.icns "$UNINSTALLER/Contents/Resources/"
  cat > "$UNINSTALLER/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>jarvis-uninstaller</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundleIdentifier</key><string>app.jarvis.uninstaller</string>
  <key>CFBundleName</key><string>Uninstall JARVIS</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSUIElement</key><true/>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
</dict>
</plist>
PLIST
  codesign --force --sign - "$UNINSTALLER"
  ln -s /Applications "$STAGE/Applications"
  cat > "$STAGE/READ ME FIRST.txt" <<TXT
JARVIS $VERSION preview (macOS, Apple silicon). UNSIGNED and NOT notarized.

1. Drag JARVIS.app onto Applications.
2. Open JARVIS. The app starts its own core (data in ~/Library/Application Support/JARVIS) and stops it
   when you quit. You may allow microphone access only if you choose to use push-to-talk.
3. This preview is not notarized by Apple. If macOS blocks first launch, verify that this is the official
   JARVIS release and review the app in System Settings > Privacy & Security before choosing whether to
   open it. Do not remove quarantine or disable Gatekeeper from Terminal.
4. By default, the core stops when you quit JARVIS. If you enabled the optional background service, the
   uninstaller removes it too.
5. To uninstall, open "Uninstall JARVIS.app" from this disk image. The uninstaller removes the optional
   background service and moves JARVIS.app to the Trash. Your data is kept unless you explicitly select
   the option to move settings, projects, local models, and logs to the Trash.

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

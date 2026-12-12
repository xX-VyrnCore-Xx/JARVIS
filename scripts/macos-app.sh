#!/usr/bin/env bash
# Builds the macOS app bundle (ADR-040): the Swift app plus the core it carries, one folder, ad hoc signed.
# Usage: scripts/macos-app.sh VERSION   ->  dist-macos/JARVIS.app and dist-macos/JARVIS-VERSION-macos-arm64.dmg (+ .sha256)
# Unsigned for Apple (no developer identity, owner decision in ADR-040): macOS asks the owner to allow it.
set -euo pipefail
VERSION="${1:?version, for example 0.4.24}"
cd "$(dirname "$0")/.."
OUT=dist-macos
rm -rf "$OUT"; mkdir -p "$OUT/JARVIS.app/Contents/MacOS" "$OUT/JARVIS.app/Contents/Resources"
swift build --package-path apps/macos -c release --product JARVIS
cargo build --locked --release -p jarvis-core --bin jarvisd --bin jarvis-worker
cargo build --locked --release -p jarvis-runner --bin jarvis-runner
BIN="$(swift build --package-path apps/macos -c release --show-bin-path)"
cp "$BIN/JARVIS" "$OUT/JARVIS.app/Contents/MacOS/JARVIS"
cp target/release/jarvisd target/release/jarvis-worker "$OUT/JARVIS.app/Contents/MacOS/"
# The sandboxed program runner (ADR-042): a nested app with its own identity and only the sandbox entitlement.
mkdir -p "$OUT/JARVIS.app/Contents/Helpers"
scripts/macos-runner.sh target/release/jarvis-runner "$OUT/JARVIS.app/Contents/Helpers" >/dev/null
# The settings the app starts with (cloud answers on, no key): the same files the Windows app embeds.
mkdir -p "$OUT/JARVIS.app/Contents/Resources/config"
cp config/app/default.toml config/app/providers.toml "$OUT/JARVIS.app/Contents/Resources/config/"
# The app icon: the same artwork the Windows app uses, so Dock, Finder and the disk image show it.
cp apps/desktop/src-tauri/icons/icon.icns "$OUT/JARVIS.app/Contents/Resources/JARVIS.icns"
cat > "$OUT/JARVIS.app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>JARVIS</string>
  <key>CFBundleDisplayName</key><string>JARVIS</string>
  <key>CFBundleIdentifier</key><string>app.jarvis.mac</string>
  <key>CFBundleExecutable</key><string>JARVIS</string>
  <key>CFBundleIconFile</key><string>JARVIS</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>15.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSLocationWhenInUseUsageDescription</key><string>JARVIS uses your approximate location, only if you switch on live facts, to tell the model the weather where you are.</string>
  <key>NSLocationUsageDescription</key><string>JARVIS uses your approximate location, only if you switch on live facts, to tell the model the weather where you are.</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
</dict></plist>
PLIST
# Ad hoc signature: not an Apple identity, so Gatekeeper still asks. Each program is signed, then the bundle.
for f in jarvisd jarvis-worker JARVIS; do codesign --force --sign - "$OUT/JARVIS.app/Contents/MacOS/$f"; done
codesign --force --sign - "$OUT/JARVIS.app"
codesign --verify --strict "$OUT/JARVIS.app"
# One disk image with an install window: the app, a shortcut to Applications and an arrow between them.
# `dmgbuild` (pure Python, no Finder session needed) writes the window layout; if it cannot run, a plain image
# is made instead and says so, and the `macos` CI job fails on a missing layout. `ditto` keeps the signature intact.
DMG="$OUT/JARVIS-${VERSION}-macos-arm64.dmg"
rm -f "$DMG"
TMP="$(mktemp -d /tmp/jarvis-dmg.XXXXXX)"
if python3 -m venv "$TMP/venv" && "$TMP/venv/bin/pip" install --quiet "dmgbuild==1.6.1" \
   && python3 scripts/dmg/make-background.py "$TMP/background.png" \
   && "$TMP/venv/bin/dmgbuild" -s scripts/dmg/settings.py -D app="$OUT/JARVIS.app" -D background="$TMP/background.png" \
        -D icon=apps/desktop/src-tauri/icons/icon.icns "Install JARVIS ${VERSION}" "$DMG"; then
  echo "disk image with the install window"
else
  echo "WARNING: the install window could not be built; making a plain disk image" >&2
  STAGE="$TMP/stage"; mkdir -p "$STAGE"
  ditto "$OUT/JARVIS.app" "$STAGE/JARVIS.app"
  ln -s /Applications "$STAGE/Applications"
  hdiutil create -volname "JARVIS ${VERSION}" -srcfolder "$STAGE" -ov -format UDZO "$DMG"
fi
rm -rf "$TMP"
hdiutil verify "$DMG"
( cd "$OUT" && shasum -a 256 "$(basename "$DMG")" > "$(basename "$DMG").sha256" )
ls -l "$OUT"

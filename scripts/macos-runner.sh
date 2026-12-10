#!/usr/bin/env bash
# Builds the sandboxed program runner as a nested app (ADR-042) and signs it ad hoc with only the App
# Sandbox entitlement. Usage: scripts/macos-runner.sh BINARY OUTDIR  ->  OUTDIR/JarvisRunner.app
# The runner binary is `jarvis-runner` from `cargo build -p jarvis-runner`.
set -euo pipefail
BIN="${1:?path to the jarvis-runner binary}"
OUT="${2:?output folder}"
APP="$OUT/JarvisRunner.app"
rm -rf "$APP"; mkdir -p "$APP/Contents/MacOS"
cp "$BIN" "$APP/Contents/MacOS/jarvis-runner"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>app.jarvis.mac.runner</string>
  <key>CFBundleExecutable</key><string>jarvis-runner</string>
  <key>CFBundleName</key><string>JarvisRunner</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSBackgroundOnly</key><true/>
</dict></plist>
PLIST
ENT="$(mktemp -t jarvis-runner-ent).plist"
cat > "$ENT" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>com.apple.security.app-sandbox</key><true/></dict></plist>
PLIST
codesign --force --sign - --entitlements "$ENT" "$APP"
rm -f "$ENT"
codesign --verify --strict "$APP"
codesign -d --entitlements - "$APP" 2>&1 | grep -q com.apple.security.app-sandbox || { echo "the runner is not sandboxed"; exit 1; }
echo "$APP/Contents/MacOS/jarvis-runner"

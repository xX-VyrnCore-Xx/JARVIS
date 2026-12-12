#!/usr/bin/env bash
# Windows installer (NSIS, x64), UNSIGNED preview. Run on a Windows machine in Git Bash (the CI job does).
# Produces dist-windows/JARVIS-<version>-x64-setup.exe and its SHA-256 file. Only the interface and the
# core are packaged; the sandboxed worker and the Apple helpers do not exist for Windows (docs/06-platforms/WINDOWS.md).
set -euo pipefail
cd "$(dirname "$0")/.."
TRIPLE=x86_64-pc-windows-msvc
VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
cargo build --release --locked -p jarvis-core -p jarvis-winui -p jarvis-winwake
mkdir -p apps/desktop/src-tauri/binaries
# Tauri sidecars are looked up as <name>-<target triple>.exe and installed next to the app as <name>.exe.
for b in jarvisd jarvis-worker jarvis-uia jarvis-wake; do
  cp "target/release/$b.exe" "apps/desktop/src-tauri/binaries/$b-$TRIPLE.exe"
done
(cd apps/desktop && pnpm install --frozen-lockfile \
  && pnpm tauri build --ci --bundles nsis --config '{"bundle":{"active":true,"targets":["nsis"],"externalBin":["binaries/jarvisd","binaries/jarvis-worker","binaries/jarvis-uia","binaries/jarvis-wake"],"icon":["icons/32x32.png","icons/128x128.png","icons/128x128@2x.png","icons/icon.ico","icons/icon.png"],"windows":{"nsis":{"installMode":"currentUser","installerIcon":"icons/icon.ico","uninstallerIcon":"icons/icon.ico","headerImage":"../../../assets/windows/nsis-header.bmp","sidebarImage":"../../../assets/windows/nsis-sidebar.bmp","installerHooks":"nsis-hooks.nsh"}}}}')
SETUP=$(ls apps/desktop/src-tauri/target/release/bundle/nsis/*-setup.exe | head -n1)
rm -rf dist-windows && mkdir dist-windows
OUT="dist-windows/JARVIS-${VERSION}-x64-setup.exe"
cp "$SETUP" "$OUT"
(cd dist-windows && sha256sum "$(basename "$OUT")" > "$(basename "$OUT").sha256")
WINDOWS_INSTALLER=$(cygpath -aw "$PWD/$OUT")
powershell.exe -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File scripts/tests/windows-installer-smoke.ps1 -InstallerPath "$WINDOWS_INSTALLER"
ls -l dist-windows

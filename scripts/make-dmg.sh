#!/usr/bin/env bash
# Builds the installation disk image from a staged folder: usage make-dmg.sh STAGE OUT.dmg VOLNAME
# Styled (background, icon positions, volume icon) when the Finder can be scripted; otherwise the
# plain image is produced, so a headless runner never loses the release. Prints which one was built.
set -u
STAGE=$1; OUT=$2; VOL=$3
ROOT=$(cd "$(dirname "$0")/.." && pwd)
ASSETS="$ROOT/assets/dmg"

plain() { rm -f "$OUT"; hdiutil create -quiet -volname "$VOL" -srcfolder "$STAGE" -ov -format UDZO "$OUT"; }

styled() {
  local work rw mnt
  work=$(mktemp -d) || return 1
  rw="$work/rw.dmg"
  # Retina-aware background for the Finder window.
  mkdir -p "$STAGE/.background"
  tiffutil -cathidpicheck "$ASSETS/background.png" "$ASSETS/background@2x.png" -out "$STAGE/.background/background.tiff" || return 1
  cp "$ASSETS/VolumeIcon.icns" "$STAGE/.VolumeIcon.icns" || return 1
  hdiutil create -quiet -volname "$VOL" -srcfolder "$STAGE" -ov -format UDRW "$rw" || return 1
  mnt=$(hdiutil attach -readwrite -noverify -noautoopen "$rw" | awk -F'\t' '/\/Volumes\//{print $NF; exit}')
  [ -n "$mnt" ] || return 1
  SetFile -a C "$mnt" || { hdiutil detach -quiet "$mnt"; return 1; }
  if ! osascript <<OSA
tell application "Finder"
  tell disk "$VOL"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set the bounds of container window to {200, 120, 860, 560}
    set opts to the icon view options of container window
    set arrangement of opts to not arranged
    set icon size of opts to 112
    set text size of opts to 13
    set background picture of opts to file ".background:background.tiff"
    set position of item "JARVIS.app" of container window to {170, 210}
    set position of item "Applications" of container window to {490, 210}
    set position of item "Uninstall JARVIS.app" of container window to {220, 335}
    set position of item "READ ME FIRST.txt" of container window to {455, 335}
    close
    open
    update without registering applications
    delay 2
    close
  end tell
end tell
OSA
  then hdiutil detach -quiet "$mnt" -force; return 1; fi
  sync
  hdiutil detach -quiet "$mnt" || { sleep 3; hdiutil detach -quiet "$mnt" -force; } || return 1
  rm -f "$OUT"
  hdiutil convert -quiet "$rw" -format UDZO -imagekey zlib-level=9 -o "$OUT" || return 1
  rm -rf "$work"
}

if [ "${JARVIS_PLAIN_DMG:-0}" != "1" ] && styled; then
  echo "dmg: styled image built"
else
  echo "dmg: styled build not possible here, building the plain image" >&2
  rm -rf "$STAGE/.background" "$STAGE/.VolumeIcon.icns"
  plain
  echo "dmg: plain image built"
fi
test -s "$OUT"

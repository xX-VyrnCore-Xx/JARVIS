#!/usr/bin/env bash
# Known-vulnerability scan of every locked dependency (REQ-SECURITY-004). Needs network access to the OSV
# service (api.osv.dev) and sends it public package names and versions only; CI runs it only when the
# repository variable JARVIS_ADVISORY_SCAN is 1. The comparison itself is `jarvis-check advisories`.
# An optional `advisories.allow` file lists reviewed exceptions: `ID | reason | until YYYY-MM-DD`.
#   CURL     the HTTP client (default curl); tests substitute a stub
#   OSV_URL  the batch endpoint
set -euo pipefail
cd "$(dirname "$0")/.."
CURL=${CURL:-curl}
OSV_URL=${OSV_URL:-https://api.osv.dev/v1/querybatch}
check() { cargo run -q --locked -p jarvis-check -- advisories "$@"; }
dir=$(mktemp -d); trap 'rm -rf "$dir"' EXIT
n=$(check chunks)
files=()
for ((i = 0; i < n; i++)); do
  check queries "$i" > "$dir/q$i.json"
  "$CURL" --fail --silent --show-error --max-time 60 -H 'Content-Type: application/json' --data "@$dir/q$i.json" "$OSV_URL" > "$dir/r$i.json"
  files+=("$dir/r$i.json")
done
allow=()
[ -f advisories.allow ] && allow=(--allow advisories.allow)
check check "${files[@]}" ${allow[@]+"${allow[@]}"}

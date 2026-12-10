#!/usr/bin/env bash
# ADR-041 spike S-1: does an ad hoc signed helper get the App Sandbox enforced, and what does it
# allow? It only REPORTS what it saw (one PASS/FAIL/INFO line per question); it never weakens a
# check. Needs macOS (codesign). Off macOS it only runs the unsandboxed control and says so.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/jarvis-spike.XXXXXX")"
trap 'kill $LPID 2>/dev/null; rm -rf "$work" /tmp/jarvis-spike-out.$$' EXIT
cc -O1 -o "$work/probe-free" "$here/probe.c" || { echo "HARNESS compile failed"; exit 1; }
out=/tmp/jarvis-spike-out.$$; mkdir -p "$out"
# A listener to test the network against.
python3 - "$work/port" <<'PY' &
import socket, sys, time
s = socket.socket(); s.bind(("127.0.0.1", 0)); s.listen(8)
open(sys.argv[1], "w").write(str(s.getsockname()[1]))
time.sleep(120)
PY
LPID=$!
for _ in $(seq 1 50); do [ -s "$work/port" ] && break; sleep 0.1; done
port="$(cat "$work/port")"

res() { "$@" 2>&1 | grep '^RESULT' || echo "RESULT none (no output: the program did not run)"; }

echo "== control: the same probe without the sandbox must be able to do these things =="
res "$work/probe-free" write "$out/free.txt"
res "$work/probe-free" net "$port"
if [ "$(uname)" != "Darwin" ]; then echo "INFO not macOS: sandbox questions not tested"; exit 0; fi

cp "$work/probe-free" "$work/probe-box"
codesign --force --sign - --entitlements "$here/sandbox.entitlements" "$work/probe-box" || { echo "HARNESS codesign failed"; exit 1; }
codesign -d --entitlements - "$work/probe-box" 2>&1 | grep -q app-sandbox && echo "INFO sandbox entitlement present in signature"

verdict() { # name expected-substring actual
  if echo "$3" | grep -q "$2"; then echo "PASS $1: $3"; else echo "FAIL $1: expected '$2', saw: $3"; fi; }

echo "== Q1 sandbox enforced for an ad hoc signed helper: write outside any granted folder =="
verdict Q1 "denied" "$(res "$work/probe-box" write "$out/boxed.txt")"
echo "== Q2 network blocked =="
verdict Q2 "denied" "$(res "$work/probe-box" net "$port")"
echo "== Q3 granted folder through an inherited directory descriptor =="
exec 7<"$out"
verdict Q3-fd "ok" "$(res "$work/probe-box" dirfd_write 7 via-fd.txt)"
verdict Q3-outside "denied" "$(res "$work/probe-box" write "$out/not-via-fd.txt")"
exec 7<&-
echo "== Q4 process limit: tries to start 200 children with a limit of 8 =="
echo "INFO $(res "$work/probe-box" nproc 8)"
echo "== Q5 fail closed: a helper without the sandbox entitlement must be recognised before it is started =="
if codesign -d --entitlements - "$work/probe-free" 2>&1 | grep -q app-sandbox; then echo "FAIL Q5: unsandboxed helper looks sandboxed"; else echo "PASS Q5: precheck (codesign entitlement lookup) tells them apart"; fi
exit 0

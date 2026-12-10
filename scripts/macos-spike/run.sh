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

ent="$here/sandbox.entitlements"
cat > "$work/Info.plist" <<'PL'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>app.jarvis.spike.runner</string>
<key>CFBundleExecutable</key><string>probe</string>
<key>CFBundleName</key><string>probe</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>
PL

# A: bare executable, entitlement only.  B: bare executable with identifier and embedded Info.plist.
# C: the same inside a minimal .app bundle (how an XPC service is shipped).
cp "$work/probe-free" "$work/probe-A"
codesign --force --sign - --entitlements "$ent" "$work/probe-A" || { echo "HARNESS codesign A failed"; exit 1; }
cc -O1 -o "$work/probe-B" "$here/probe.c" -sectcreate __TEXT __info_plist "$work/Info.plist" || { echo "HARNESS compile B failed"; exit 1; }
codesign --force --sign - -i app.jarvis.spike.runner --entitlements "$ent" "$work/probe-B" || { echo "HARNESS codesign B failed"; exit 1; }
mkdir -p "$work/C.app/Contents/MacOS"; cp "$work/Info.plist" "$work/C.app/Contents/"
cp "$work/probe-free" "$work/C.app/Contents/MacOS/probe"
codesign --force --sign - --entitlements "$ent" "$work/C.app" || { echo "HARNESS codesign C failed"; exit 1; }
codesign -d --entitlements - "$work/probe-A" 2>&1 | grep -q app-sandbox && echo "INFO sandbox entitlement present in signature"

# Like res, but when the program gives no answer, say how it ended and what it wrote to stderr.
run() { local o rc; o="$("$@" 2>"$work/err")"; rc=$?
  if echo "$o" | grep -q '^RESULT'; then echo "$o" | grep '^RESULT'; else echo "RESULT none exit=$rc stderr=$(head -c 300 "$work/err" | tr '\n' ' ')"; fi; }
verdict() { if echo "$3" | grep -q "$2"; then echo "PASS $1: $3"; else echo "FAIL $1: expected '$2', saw: $3"; fi; }

for v in A B C; do
  case $v in A) bin="$work/probe-A";; B) bin="$work/probe-B";; C) bin="$work/C.app/Contents/MacOS/probe";; esac
  echo "== variant $v =="
  echo "INFO control-in-variant: $(run "$bin" write "$work/ctl.txt")"
  verdict "Q1[$v] write outside the granted folder" "denied" "$(run "$bin" write "$out/boxed-$v.txt")"
  verdict "Q2[$v] network" "denied" "$(run "$bin" net "$port")"
  exec 7<"$out"
  verdict "Q3[$v] write through inherited folder descriptor" "ok" "$(run "$bin" dirfd_write 7 via-fd-$v.txt)"
  exec 7<&-
  echo "INFO Q3b[$v] write in the helper's own container: $(run "$bin" home_write spike-own.txt)"
  echo hi > "$out/exists.txt"; exec 7<"$out"
  echo "INFO Q3c[$v] read an existing file through the inherited descriptor: $(run "$bin" dirfd_read 7 exists.txt)"
  exec 7<&-
  if [ "$v" != A ]; then
    echo "INFO Q6[$v] child of the helper, a system program: $(run "$bin" exec /bin/echo hi)"
    echo "INFO Q6b[$v] child writes in the helper's container (expect exit=0): $(run "$bin" exec /bin/sh -c 'echo x > "$HOME/child.txt"')"
    echo "INFO Q6c[$v] child writes outside (expect a non-zero exit): $(run "$bin" exec /bin/sh -c "echo x > $out/child-out-$v.txt")"
    echo "INFO Q6d[$v] child opens the network (expect a non-zero exit): $(run "$bin" exec /usr/bin/curl -s -m 3 "http://127.0.0.1:$port/")"
    echo "INFO Q6e[$v] child runs a program copied into the container: $(run "$bin" exec /bin/sh -c 'cp /bin/echo "$HOME/myecho" && "$HOME/myecho" copied')"
  fi
  base=$(ps -u "$(id -u)" | wc -l | tr -d ' ')
  echo "INFO Q4[$v] limit=$((base+8)) over the $base processes of this user: $(run "$bin" nproc $((base+8)))"
done
echo "INFO sandbox log: $(log show --last 3m --predicate 'sender == "Sandbox" OR sender == "amfid" OR eventMessage CONTAINS "spike"' 2>/dev/null | tail -n 12 | tr '\n' '|' | head -c 1500)"
echo "== Q5 fail closed: a helper without the sandbox entitlement must be recognised before it is started =="
if codesign -d --entitlements - "$work/probe-free" 2>&1 | grep -q app-sandbox; then echo "FAIL Q5: unsandboxed helper looks sandboxed"; else echo "PASS Q5: precheck (codesign entitlement lookup) tells them apart"; fi
exit 0

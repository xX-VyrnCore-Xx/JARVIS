#!/usr/bin/env bash
# Tests for scripts/ci-sign.sh: it must refuse without a key, never print the key, give the build a
# private file and remove it on every exit path. Uses a stub build; nothing is signed for real.
set -uo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL ci-sign: $1" >&2; exit 1; }
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
SECRET="0123456789abcdef-SECRET-KEY-MATERIAL-fedcba9876543210"

# 1. no key: refuse, build not run
out=$(env -u JARVIS_SIGNING_KEY JARVIS_TRUST_PUBLIC_KEY=pub BUILD_CMD="touch $work/ran" scripts/ci-sign.sh 2>&1); rc=$?
[ $rc -ne 0 ] || fail "ran without a key"
[ ! -e "$work/ran" ] || fail "the build ran without a key"
echo "$out" | grep -q "no signing key" || fail "no explanation without a key"

# 2. an empty key is no key
JARVIS_SIGNING_KEY="" JARVIS_TRUST_PUBLIC_KEY=pub BUILD_CMD="touch $work/ran" scripts/ci-sign.sh >/dev/null 2>&1 && fail "ran with an empty key"

# 3. key but nothing to verify with: refuse
JARVIS_SIGNING_KEY="$SECRET" BUILD_CMD="touch $work/ran" env -u JARVIS_TRUST_PUBLIC_KEY scripts/ci-sign.sh >/dev/null 2>&1 && fail "signed without a public key"
[ ! -e "$work/ran" ] || fail "the build ran without a public key"

# 4. normal run: private file with the key, value not in the environment, nothing printed, file removed
cat > "$work/build.sh" <<EOF
#!/usr/bin/env bash
f="\$JARVIS_SIGNING_KEY_FILE"
[ -f "\$f" ] || exit 11
[ "\$(stat -f %Lp "\$f")" = "600" ] || exit 12
[ "\$(tr -d '\n' < "\$f")" = "$SECRET" ] || exit 13
[ -z "\${JARVIS_SIGNING_KEY:-}" ] || exit 14
echo "\$f" > "$work/path"
echo "building (stub)"
EOF
chmod +x "$work/build.sh"
out=$(JARVIS_SIGNING_KEY="$SECRET" JARVIS_TRUST_PUBLIC_KEY=pub BUILD_CMD="$work/build.sh" scripts/ci-sign.sh 2>&1); rc=$?
[ $rc -eq 0 ] || fail "normal run failed ($rc): $out"
echo "$out" | grep -q "$SECRET" && fail "the key was printed"
[ ! -e "$(cat "$work/path")" ] || fail "the key file was left behind"

# 5. a failing build still removes the file and still does not print the key
cat > "$work/bad.sh" <<EOF
#!/usr/bin/env bash
echo "\$JARVIS_SIGNING_KEY_FILE" > "$work/path2"
exit 7
EOF
chmod +x "$work/bad.sh"
out=$(JARVIS_SIGNING_KEY="$SECRET" JARVIS_TRUST_PUBLIC_KEY=pub BUILD_CMD="$work/bad.sh" scripts/ci-sign.sh 2>&1); rc=$?
[ $rc -eq 7 ] || fail "the build's failure was not passed on ($rc)"
echo "$out" | grep -q "$SECRET" && fail "the key was printed after a failure"
[ ! -e "$(cat "$work/path2")" ] || fail "the key file was left behind after a failure"

# 6. the script never traces and only expands the key into the private file
grep -n 'set -x' scripts/ci-sign.sh | grep -v 'set +x' && fail "the script can trace the key"
uses=$(grep -nE '\$\{?JARVIS_SIGNING_KEY([^_A-Z]|$)' scripts/ci-sign.sh | grep -vE 'if \[ -z|keyfile' || true)
[ -z "$uses" ] || fail "the key value is expanded somewhere other than the key file: $uses"
echo "PASS ci-sign"

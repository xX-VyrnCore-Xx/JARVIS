#!/usr/bin/env bash
# Tests for scripts/advisory-scan.sh with a stand-in for the OSV service: no network is used.
set -uo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL advisory-scan: $1" >&2; exit 1; }
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
cat > "$work/curl" <<'EOF'
#!/usr/bin/env bash
# Stand-in for `curl --data @query URL`: answers every query with no vulnerabilities, or (STUB=vuln) with
# one on the first query of each request, or fails like a dead network (STUB=down), or lies about the size.
[ "${STUB:-}" = "down" ] && { echo "curl: (7) could not connect" >&2; exit 7; }
file=""
for a in "$@"; do case "$a" in @*) file="${a#@}";; esac; done
n=$(grep -o '"package"' "$file" | wc -l | tr -d ' ')
[ "${STUB:-}" = "short" ] && n=$((n - 1))
printf '{"results":['
for ((i = 0; i < n; i++)); do
  [ $i -gt 0 ] && printf ','
  if [ "${STUB:-}" = "vuln" ] && [ $i -eq 0 ]; then printf '{"vulns":[{"id":"RUSTSEC-2099-0001"}]}'; else printf '{}'; fi
done
printf ']}'
EOF
chmod +x "$work/curl"
CURL="$work/curl" scripts/advisory-scan.sh > "$work/clean.out" 2>&1 || fail "a clean answer must pass: $(cat "$work/clean.out")"
grep -q "PASS advisories" "$work/clean.out" || fail "no PASS line"
STUB=vuln CURL="$work/curl" scripts/advisory-scan.sh > "$work/vuln.out" 2>&1 && fail "a vulnerable answer must fail"
grep -q "RUSTSEC-2099-0001" "$work/vuln.out" || fail "the advisory is not named"
STUB=down CURL="$work/curl" scripts/advisory-scan.sh > "$work/down.out" 2>&1 && fail "an unreachable service must fail, not pass"
STUB=short CURL="$work/curl" scripts/advisory-scan.sh > "$work/short.out" 2>&1 && fail "an answer of the wrong size must fail"
echo "PASS advisory-scan"

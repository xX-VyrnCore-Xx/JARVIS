#!/usr/bin/env bash
# Invariants of the CI workflows that guard secrets and network use.
set -uo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL workflows: $1" >&2; exit 1; }
rel=.github/workflows/release.yml; ci=.github/workflows/ci.yml
for f in "$rel" "$ci"; do
  grep -q "pull_request_target" "$f" && fail "$f runs untrusted code with secrets (pull_request_target)"
  grep -qE "^permissions:" "$f" || fail "$f does not restrict its token"
  grep -qE "contents: read" "$f" || fail "$f token is not read-only"
done
grep -qE "^\s+pull_request" "$rel" && fail "the release runs on pull requests"
[ "$(grep -c 'secrets\.' "$rel")" = "1" ] || fail "the release must reference exactly one secret"
grep -q 'JARVIS_SIGNING_KEY: ${{ secrets.JARVIS_SIGNING_KEY }}' "$rel" || fail "the signing key is not passed as a step secret"
grep -q "scripts/ci-sign.sh" "$rel" || fail "the release does not use the signing script"
grep -qE "echo .*secrets|set -x|ACTIONS_STEP_DEBUG" "$rel" && fail "the release could print a secret"
grep -q "secrets\." "$ci" && fail "the check workflow must not use secrets"
grep -q "if: vars.JARVIS_ADVISORY_SCAN == '1'" "$ci" || fail "the advisory scan (network) must be opt-in"
echo "PASS workflows"

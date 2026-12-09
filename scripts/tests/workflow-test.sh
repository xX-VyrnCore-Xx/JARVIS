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
# Publishing: one job may write, only on a version tag, and it prunes to at least two releases.
[ "$(grep -c 'contents: write' "$rel")" = "1" ] || fail "the release workflow must have exactly one write permission"
grep -q 'contents: write' "$ci" && fail "the check workflow must not write"
grep -q "startsWith(github.ref, 'refs/tags/v')" "$rel" || fail "publishing must be limited to version tags"
grep -q "KEEP=2 scripts/prune-releases.sh --yes" "$rel" || fail "the release workflow must prune to the newest two"
grep -qE "KEEP=[01]( |$)" "$rel" && fail "the release workflow must keep at least two"
grep -q 'GH_TOKEN: ${{ github.token }}' "$rel" || fail "the release token must be the workflow token"
# The Windows installer is attached by its own workflow: only after a successful release run of a version tag.
win=.github/workflows/windows-release.yml
grep -q "pull_request" "$win" && fail "the Windows release workflow must not run on pull requests"
grep -q "workflow_dispatch" "$win" || fail "the Windows release must be started by name"
grep -q '\^v\[0-9\]' "$win" || fail "the Windows release must be limited to version tags"
grep -q "secrets\." "$win" && fail "the Windows release must not use secrets"
# The macOS gate and the Windows checks are separate workflows (docs/07-engineering/PLATFORM_TEAMS.md).
cw=.github/workflows/ci-windows.yml
grep -q "windows-latest" "$ci" && fail "the macOS gate must not contain Windows jobs"
grep -q "macos-latest" "$cw" && fail "the Windows checks must not run on macOS"
grep -q "pull_request_target" "$cw" && fail "$cw runs untrusted code with secrets (pull_request_target)"
grep -q "secrets\." "$cw" && fail "the Windows checks must not use secrets"
grep -q "contents: write" "$cw" && fail "the Windows checks must not write"
grep -qE "^name: ci$" "$ci" || fail "auto-tag waits for a workflow named ci"
echo "PASS workflows"

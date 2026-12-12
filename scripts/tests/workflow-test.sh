#!/usr/bin/env bash
# Invariants of the CI workflows that guard secrets and network use.
set -uo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL workflows: $1" >&2; exit 1; }
wf=.github/workflows
ci=$wf/ci.yml; win=$wf/windows-release.yml; mac=$wf/mac-preview.yml; tag=$wf/auto-tag.yml
for f in "$ci" "$win" "$mac" "$tag"; do
  [ -f "$f" ] || fail "$f is missing"
  grep -q "pull_request_target" "$f" && fail "$f runs untrusted code with secrets (pull_request_target)"
  grep -qE "^permissions:" "$f" || fail "$f does not restrict its token"
  # ADR-046: the Windows release may read exactly the two update-signing secrets and nothing else.
  if [ "$f" = "$win" ]; then
    bad=$(grep -o 'secrets\.[A-Za-z_]*' "$f" | sort -u | grep -vxE 'secrets\.(TAURI_SIGNING_PRIVATE_KEY|TAURI_SIGNING_PRIVATE_KEY_PASSWORD)')
    [ -z "$bad" ] || fail "$f uses a secret that is not the update signing key: $bad"
  else
    grep -q "secrets\." "$f" && fail "$f must not use secrets"
  fi
done
# The gate (ADR-034): Windows is the product; it checks the interface and the core on Windows, the rest on Linux.
grep -qE "^name: ci$" "$ci" || fail "auto-tag waits for a workflow named ci"
grep -q "windows-latest" "$ci" || fail "the gate must run on Windows"
grep -q "macos-latest" "$ci" && fail "the gate must not depend on a macOS runner"
grep -qE "contents: read" "$ci" || fail "the gate token is not read-only"
grep -q "contents: write" "$ci" && fail "the gate must not write"
grep -q "continue-on-error" "$ci" && fail "no step of the gate may be allowed to fail"
grep -q "if: vars.JARVIS_ADVISORY_SCAN == '1'" "$ci" || fail "the advisory scan (network) must be opt-in"
# The release: the Windows installer, published only by a run started by name for a version tag.
grep -q "pull_request" "$win" && fail "the release workflow must not run on pull requests"
grep -q "workflow_dispatch" "$win" || fail "the release must be started by name"
grep -q '\^v\[0-9\]' "$win" || fail "the release must be limited to version tags"
[ "$(grep -c 'contents: write' "$win")" = "2" ] || fail "the release workflow must have exactly two write permissions (publish, prune)"
grep -q "KEEP=2 scripts/prune-releases.sh --yes" "$win" || fail "the release workflow must prune to the newest two"
grep -qE "KEEP=[01]( |$)" "$win" && fail "the release workflow must keep at least two"
grep -q 'GH_TOKEN: ${{ github.token }}' "$win" || fail "the release token must be the workflow token"
grep -qE "echo .*secrets|set -x|ACTIONS_STEP_DEBUG" "$win" && fail "the release could print a secret"
grep -q "windows-release.yml" "$tag" || fail "auto-tag must start the Windows release"
# The macOS preview: interface only, never a gate, never a signing key, publishes only to a release by tag.
grep -q "pull_request" "$mac" && fail "the macOS preview must not run on pull requests"
grep -q '\^v\[0-9\]' "$mac" || fail "the macOS preview must be limited to version tags"
[ "$(grep -c 'contents: write' "$mac")" = "1" ] || fail "the macOS preview must have exactly one write permission"
grep -qE "^name: ci$" "$mac" && fail "the macOS preview must not be called ci"
[ -f "$wf/release.yml" ] && fail "the macOS release workflow was removed with the macOS client (ADR-034)"
# The native macOS app: built from a version tag that has a release, never a gate, never a signing key.
macrel=$wf/mac-release.yml
[ -f "$macrel" ] || fail "mac-release.yml is missing"
grep -q "pull_request" "$macrel" && fail "the macOS app build must not run on pull requests"
grep -q '\^v\[0-9\]' "$macrel" || fail "the macOS app build must be limited to version tags"
[ "$(grep -c 'contents: write' "$macrel")" = "1" ] || fail "the macOS app build must have exactly one write permission"
grep -qE "^name: ci$" "$macrel" && fail "the macOS app build must not be called ci"
grep -qiE "secrets\.|certificate|notar" "$macrel" && fail "the macOS app build must not use signing secrets"
echo "PASS workflows"

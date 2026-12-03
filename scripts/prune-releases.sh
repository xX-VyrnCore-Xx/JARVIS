#!/usr/bin/env bash
# Release retention: keep the newest KEEP published releases (default 2, never fewer than 2) and delete
# every older one together with its tag, to free space. Drafts are never counted and never deleted.
# It only prints what it would delete unless called with --yes. It fails closed: if the list cannot be
# read or understood, nothing is deleted.
#   scripts/prune-releases.sh [--yes]
# Environment: KEEP (default 2), GH (the gh command, replaced by a stand-in in the tests).
set -uo pipefail
KEEP="${KEEP:-2}"
GH="${GH:-gh}"
YES=0
[ "${1:-}" = "--yes" ] && YES=1
case "$KEEP" in ''|*[!0-9]*) echo "refused: KEEP must be a number" >&2; exit 2;; esac
if [ "$KEEP" -lt 2 ]; then echo "refused: at least two releases are always kept" >&2; exit 2; fi
raw=$($GH release list --limit 200 --json tagName,createdAt,isDraft) || { echo "cannot list releases; nothing deleted" >&2; exit 1; }
doomed=$(printf '%s' "$raw" | python3 -c '
import json, sys
keep = int(sys.argv[1])
try:
    rows = json.load(sys.stdin)
    assert isinstance(rows, list)
    pub = [r for r in rows if not r["isDraft"]]
    for r in pub:
        assert isinstance(r["tagName"], str) and r["tagName"] and isinstance(r["createdAt"], str)
except Exception:
    sys.exit(3)
pub.sort(key=lambda r: r["createdAt"], reverse=True)
for r in pub[keep:]:
    print(r["tagName"])
' "$KEEP") || { echo "unexpected release list; nothing deleted" >&2; exit 1; }
if [ -z "$doomed" ]; then echo "nothing to delete (keeping the newest $KEEP)"; exit 0; fi
for tag in $doomed; do
  if [ "$YES" = 1 ]; then
    $GH release delete "$tag" --yes --cleanup-tag || { echo "could not delete $tag" >&2; exit 1; }
    echo "deleted $tag"
  else
    echo "would delete $tag (run with --yes)"
  fi
done

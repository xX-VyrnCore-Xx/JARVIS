#!/usr/bin/env bash
# The release retention script keeps at least two releases, never touches drafts, and fails closed.
set -uo pipefail
cd "$(dirname "$0")/../.."
fail() { echo "FAIL prune-releases: $1" >&2; exit 1; }
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
# A stand-in gh: `release list` prints $LIST (or fails), `release delete` is recorded.
cat > "$work/gh" <<'EOF'
#!/usr/bin/env bash
if [ "$1 $2" = "release list" ]; then
  [ -n "${GH_FAIL:-}" ] && exit 1
  printf '%s' "$LIST"; exit 0
fi
if [ "$1 $2" = "release delete" ]; then echo "$*" >> "$CALLS"; exit 0; fi
exit 9
EOF
chmod +x "$work/gh"
export GH="$work/gh" CALLS="$work/calls"
five='[{"tagName":"v3","createdAt":"2026-03-01T00:00:00Z","isDraft":false},{"tagName":"v1","createdAt":"2026-01-01T00:00:00Z","isDraft":false},{"tagName":"v5","createdAt":"2026-05-01T00:00:00Z","isDraft":false},{"tagName":"v2","createdAt":"2026-02-01T00:00:00Z","isDraft":false},{"tagName":"v4","createdAt":"2026-04-01T00:00:00Z","isDraft":false},{"tagName":"draft-7","createdAt":"2025-01-01T00:00:00Z","isDraft":true}]'
: > "$CALLS"
LIST="$five" scripts/prune-releases.sh --yes >/dev/null || fail "pruning five releases failed"
[ "$(sort "$CALLS" | tr '\n' '|')" = "release delete v1 --yes --cleanup-tag|release delete v2 --yes --cleanup-tag|release delete v3 --yes --cleanup-tag|" ] || fail "wrong deletions: $(cat "$CALLS")"
grep -q "draft-7" "$CALLS" && fail "a draft was deleted"
: > "$CALLS"
out=$(LIST="$five" scripts/prune-releases.sh) || fail "dry run failed"
[ ! -s "$CALLS" ] || fail "a dry run deleted something"
echo "$out" | grep -q "would delete v1" || fail "a dry run did not say what it would delete"
for n in 0 1 abc -3; do
  KEEP="$n" LIST="$five" scripts/prune-releases.sh --yes >/dev/null 2>&1 && fail "KEEP=$n was accepted"
done
[ ! -s "$CALLS" ] || fail "a refused run deleted something"
two='[{"tagName":"a","createdAt":"2026-01-01T00:00:00Z","isDraft":false},{"tagName":"b","createdAt":"2026-02-01T00:00:00Z","isDraft":false}]'
LIST="$two" scripts/prune-releases.sh --yes >/dev/null || fail "two releases failed"
LIST='[{"tagName":"a","createdAt":"2026-01-01T00:00:00Z","isDraft":false}]' scripts/prune-releases.sh --yes >/dev/null || fail "one release failed"
[ ! -s "$CALLS" ] || fail "releases were deleted although only two or fewer exist"
GH_FAIL=1 LIST="$five" scripts/prune-releases.sh --yes >/dev/null 2>&1 && fail "an unreadable list was accepted"
for bad in 'not json' '{"a":1}' '[{"tagName":"x"}]' '[{"tagName":"","createdAt":"2026-01-01T00:00:00Z","isDraft":false}]'; do
  LIST="$bad" scripts/prune-releases.sh --yes >/dev/null 2>&1 && fail "a malformed list was accepted: $bad"
done
[ ! -s "$CALLS" ] || fail "a malformed list led to deletions"
KEEP=3 LIST="$five" scripts/prune-releases.sh --yes >/dev/null || fail "KEEP=3 failed"
[ "$(wc -l < "$CALLS" | tr -d ' ')" = "2" ] || fail "KEEP=3 should delete two of five"
echo "PASS prune-releases"

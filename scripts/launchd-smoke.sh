#!/usr/bin/env bash
# OWNER ACTION (decision D8): checks the real launchd behavior of the core in your login session.
# It installs a *throw-away* agent (label dev.jarvis.smoke.<pid>, temporary data), waits for it to run,
# kills it, expects launchd to start it again with a new process id, then removes everything. Nothing here
# is run by CI or by the test suite. Run:  scripts/launchd-smoke.sh
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build -q --release -p jarvis-core
JD="$PWD/target/release/jarvisd"
label="dev.jarvis.smoke.$$"
work=$(mktemp -d "${TMPDIR:-/tmp}/jarvis-smoke.XXXXXX")
cleanup() { "$JD" service uninstall --label "$label" --yes >/dev/null 2>&1 || true; rm -rf "$work"; }
trap cleanup EXIT
args=(--label "$label" --data "$work/data" --ipc "$work/ipc" --worker "$PWD/target/release/jarvis-worker" --log-dir "$work/logs" --no-notify)
pid_of() { "$JD" service status --label "$label" | sed -n 's/.*pid: Some(\([0-9]*\)).*/\1/p'; }
wait_pid() { for _ in $(seq 1 40); do p=$(pid_of); [ -n "$p" ] && { echo "$p"; return 0; }; sleep 0.5; done; return 1; }

echo "1. print the definition (changes nothing)"; "$JD" service print "${args[@]}" | head -5
echo "2. install and load"; "$JD" service install "${args[@]}" --yes
first=$(wait_pid) || { echo "FAIL: the agent did not start"; exit 1; }
echo "   running as pid $first"
for _ in $(seq 1 20); do [ -S "$work/ipc/core.sock" ] && break; sleep 0.5; done
[ -S "$work/ipc/core.sock" ] || { echo "FAIL: the core never opened its socket"; exit 1; }
echo "3. kill it; launchd must start it again"
kill -9 "$first"
second=""
for _ in $(seq 1 60); do p=$(pid_of || true); if [ -n "$p" ] && [ "$p" != "$first" ]; then second=$p; break; fi; sleep 0.5; done
[ -n "$second" ] || { echo "FAIL: not restarted after a kill"; exit 1; }
echo "   restarted as pid $second"
echo "4. uninstall"; "$JD" service uninstall --label "$label" --yes
for _ in $(seq 1 20); do [ -z "$(pid_of || true)" ] && break; sleep 0.5; done
[ -z "$(pid_of || true)" ] || { echo "FAIL: still loaded after uninstall"; exit 1; }
[ ! -e "$HOME/Library/LaunchAgents/$label.plist" ] || { echo "FAIL: definition left behind"; exit 1; }
echo "PASS launchd-smoke: installed, restarted after a kill ($first -> $second), removed"

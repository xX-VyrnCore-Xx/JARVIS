#!/usr/bin/env bash
# Release build with a signing key held as a CI secret (REQ-SECURITY-004). Refuses to run without the key,
# keeps the key in a private temporary file that is removed on every exit path, and never prints it.
#   JARVIS_SIGNING_KEY       the private key (secret): the contents of a `jarvis-check keygen` file
#   JARVIS_TRUST_PUBLIC_KEY  the matching public key (not secret): used to verify what was just signed
#   BUILD_CMD                the build to run (default scripts/build.sh); tests substitute a stub
set -euo pipefail
set +x
cd "$(dirname "$0")/.."
if [ -z "${JARVIS_SIGNING_KEY:-}" ]; then
  echo "ci-sign: no signing key (JARVIS_SIGNING_KEY is empty); refusing to build a release" >&2
  exit 1
fi
if [ -z "${JARVIS_TRUST_PUBLIC_KEY:-}" ]; then
  echo "ci-sign: JARVIS_TRUST_PUBLIC_KEY is empty; refusing to sign something that cannot be verified" >&2
  exit 1
fi
umask 077
keyfile=$(mktemp "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/jarvis-key.XXXXXX")
trap 'rm -f "$keyfile"' EXIT
printf '%s\n' "$JARVIS_SIGNING_KEY" > "$keyfile"
chmod 600 "$keyfile"
unset JARVIS_SIGNING_KEY   # the build gets the file, not the value
export JARVIS_SIGNING_KEY_FILE="$keyfile"
${BUILD_CMD:-scripts/build.sh}

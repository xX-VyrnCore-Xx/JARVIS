#!/usr/bin/env bash
# Installs the repo-local pre-commit gate (links, secrets, registry, ADR lock).
set -euo pipefail
cd "$(dirname "$0")/.."
git config core.hooksPath scripts/hooks
chmod +x scripts/hooks/pre-commit
echo "pre-commit hook enabled (core.hooksPath=scripts/hooks)"

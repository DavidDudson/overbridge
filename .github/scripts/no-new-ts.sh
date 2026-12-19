#!/usr/bin/env bash
# Fails when a pull request adds a TypeScript file. Reads the paths the PR added on stdin, one per line.
# The TypeScript sources are being ported to Rust; deleting and editing them is fine, new ones are not.
set -euo pipefail

bad=$(grep -E '\.(ts|tsx|mts|cts)$' || true)
if [ -n "$bad" ]; then
  echo "no-new-ts: new TypeScript files are not allowed (write it in Rust):" >&2
  printf '  %s\n' "$bad" >&2
  exit 1
fi

#!/usr/bin/env bash
# The gates an agent push runs (overbridge.yml `pre-commit.run`). Nothing here compiles, so the check stays in the
# light lane of the queue.
set -euo pipefail
cargo fmt --all
taplo fmt
bash .github/scripts/docs-allowlist.sh
bash .github/scripts/prompt-lint.sh
cargo-machete --with-metadata

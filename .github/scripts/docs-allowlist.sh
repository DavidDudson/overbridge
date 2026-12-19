#!/usr/bin/env bash
# Fails on a file under docs/ that is banned by name or not on the allow-list.
# Decisions, spikes, architecture notes and migration notes belong in GitHub issues or .agents/rules, not docs/.
# Usage: docs-allowlist.sh [root]   (root defaults to the repo root)
set -euo pipefail

root="${1:-$(git rev-parse --show-toplevel)}"
allowed='
docs/bench/baseline.json
docs/config-sections-reference.md
docs/config-sections.md
docs/gui/parity.json
docs/rust-style.md
docs/stats-export.md
docs/stats-export.sample.jsonl
'
banned='(^|[/_.-])(adr|adrs|decisions?|spikes?|architecture|migrat[a-z]*|rfcs?|design-notes?)([/_.-]|$)'

legacy="${DOCS_LEGACY:-$(dirname "$0")/docs-legacy.txt}"
status=0
while IFS= read -r f; do
  [ -n "$f" ] || continue
  if [ -f "$legacy" ] && grep -qxF "$f" "$legacy"; then continue; fi
  if printf '%s\n' "$f" | grep -qiE "$banned"; then
    echo "$f: decision, spike, architecture and migration notes are not kept in docs/; use a GitHub issue or an .agents/rules file" >&2
    status=1
  elif ! printf '%s' "$allowed" | grep -qxF "$f"; then
    echo "$f: not on the docs/ allow-list (.github/scripts/docs-allowlist.sh); put agent rules in .agents/rules and records in GitHub issues" >&2
    status=1
  fi
done < <(cd "$root" && find docs -type f 2>/dev/null | sort)

exit "$status"

#!/usr/bin/env bash
# Fails on an ALL-CAPS directive or a written-reasoning prompt in .agents/rules.
# Fenced code, inline code spans and quoted text are skipped. The same check runs on the plugin skills in `overbridge skills lint`.
# Usage: prompt-lint.sh [root]   (root defaults to the repo root)
set -euo pipefail

root="${1:-$(git rev-parse --show-toplevel)}"
caps='(^|[^A-Za-z])(NEVER|MUST|ALWAYS|IMPORTANT|CRITICAL)([^A-Za-z]|$)'
reasoning='<thinking>|think (step[- ]by[- ]step|out loud|aloud)|show your (reasoning|work)|explain your reasoning|write out your reasoning'

status=0
while IFS= read -r f; do
  [ -n "$f" ] || continue
  hits=$(awk -v caps="$caps" -v reasoning="$reasoning" -v file="$f" '
    /^[[:space:]]*```/ { fenced = !fenced; next }
    fenced { next }
    {
      line = $0
      gsub(/`[^`]*`/, "", line)
      gsub(/"[^"]*"/, "", line)
      if (match(line, caps)) print file ":" NR ": ALL-CAPS directive: write the plain imperative"
      if (match(tolower(line), tolower(reasoning))) print file ":" NR ": asks for written-out reasoning: state the task, not the thinking"
    }' "$root/$f")
  if [ -n "$hits" ]; then
    printf '%s\n' "$hits" >&2
    status=1
  fi
done < <(cd "$root" && find .agents/rules -type f -name '*.md' 2>/dev/null | sort)

exit "$status"

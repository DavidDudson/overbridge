#!/usr/bin/env bash
# Records the goldens in this folder from the TypeScript CLI (run it from the repo root, at a commit that still has it):
#   crates/ob-life/tests/golden/record.sh [ts-cli-command...]   default: bun src/cli.ts
# Each case runs over a fresh world.sh root; the golden is the exit code, stderr and state.json, with the root, commit ids and
# ISO times replaced by @ROOT@, <sha> and <at>.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$PWD"
cli=("$@")
[ "$#" -eq 0 ] && cli=(bun "$repo/src/cli.ts")
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
grep -v '^#' "$here/cases.txt" | while IFS='|' read -r name bound args; do
  name="$(echo "$name" | xargs)"; bound="$(echo "$bound" | xargs)"
  root="$work/$name"
  "$here/world.sh" "$root"
  root="$(cd "$root" && pwd -P)"
  eval "set -- $args"
  [ "$bound" = "-" ] && bound=""
  set +e
  err="$(cd "$root" && OVERBRIDGE_ROOT="$root" OVERBRIDGE_NAME="$bound" "${cli[@]}" "$@" 2>&1 >/dev/null)"
  code=$?
  set -e
  {
    echo "exit $code"
    echo "$err"
    echo "--- state"
    cat "$root/.overbridge/state.json"
  } | sed -e "s#$root#@ROOT@#g" -E -e 's/[0-9a-f]{40}/<sha>/g' -e 's/20[0-9]{2}-[0-9]{2}-[0-9]{2}T[0-9:.]+Z/<at>/g' > "$here/$name.txt"
done

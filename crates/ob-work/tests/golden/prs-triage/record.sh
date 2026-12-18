#!/usr/bin/env bash
# Records the goldens in this folder from the TypeScript CLI (run it from the repo root, at a commit that still has it):
#   (the case "never" runs over root-empty/, which has no list)
#   crates/ob-work/tests/golden/prs-triage/record.sh [ts-cli-command...]   default: bun src/cli.ts
# Each case runs over a fresh copy of root/ with --cached, so no gh runs. The golden is the exit code, stderr, stdout and the
# pr-triage.json it wrote, with the root replaced by @ROOT@ and the record's own time by <at>.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$PWD"
cli=("$@")
[ "$#" -eq 0 ] && cli=(bun "$repo/src/cli.ts")
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
for name in plain json bad-flag never; do
  case "$name" in
    plain) args=(prs triage --cached) ;;
    json) args=(prs triage --cached --json) ;;
    bad-flag) args=(prs triage --force) ;;
    never) args=(prs triage --cached) ;;
  esac
  root="$work/$name"
  source="root"
  [ "$name" = never ] && source="root-empty"
  cp -r "$here/$source" "$root"
  root="$(cd "$root" && pwd -P)"
  set +e
  err="$(cd "$root" && OVERBRIDGE_ROOT="$root" OVERBRIDGE_NAME="" OVERBRIDGE_SESSION=ob-golden-none OVERBRIDGE_SELF=ob "${cli[@]}" "${args[@]}" 2>&1 >"$work/out")"
  code=$?
  set -e
  {
    echo "exit $code"
    echo "$err"
    echo "--- out"
    cat "$work/out"
    echo "--- record"
    cat "$root/.overbridge/pr-triage.json" 2>/dev/null || echo "(none)"
  } | sed -e "s#$root#@ROOT@#g" -E -e 's/^(  )?"at": "[^"]+"/\1"at": "<at>"/' > "$here/$name.txt"
done

#!/usr/bin/env bash
# Fails a PR (from PR_TITLE and PR_BODY) that owes user-facing material and does not carry it.
# feat: a docs change and a new changelog entry whose media is a recorded demo, or a "Not user-facing: <reason>" line.
# breaking: a new entry with breaking = true and a docs page, or a "Migration: no action needed" line.
# stdin: `git diff --name-status --no-renames --diff-filter=AM` of the PR. ENTRY_ROOT exists for the tests.
set -euo pipefail

root=${ENTRY_ROOT:-.}
title=${PR_TITLE:-}
# commented-out lines of the PR template state nothing
body=$(printf '%s\n' "${PR_BODY:-}" | tr -d '\r' | sed 's/<!--.*-->//g; /^[[:space:]]*<!--/,/-->/d')

says() { grep -qE "^[*[:space:]-]*$1" <<<"$body"; }

feat=false breaking=false
if grep -qE '^feat(\([^)]*\))?!?:' <<<"$title" && ! says 'Not user-facing:[*[:space:]]*[^*[:space:]]'; then feat=true; fi
if grep -qE '^[a-z]+(\([^)]*\))?!:' <<<"$title" || says 'BREAKING[ -]CHANGE:'; then breaking=true; fi

docs=false demo=false marked=false guide=false
while IFS=$'\t' read -r status path || [ -n "$status" ]; do
  case "$path" in
    site/content/docs/* | README.md | docs/manual.md) docs=true ;;
    changelog/*.md)
      [ "$status" = A ] || continue
      media=$(sed -n 's/^media = "demos\/\(.*\)"$/\1/p' "$root/$path")
      if [ -n "$media" ] && grep -qsxF "video = \"$media\"" "$root"/site/demos/*.toml; then demo=true; fi
      if grep -q '^breaking = true' "$root/$path"; then
        marked=true
        page=$(sed -n 's/^docs = "\(.*\)"$/\1/p' "$root/$path")
        if [ -n "$page" ] && [ -f "$root/site/content/$page" ]; then guide=true; fi
      fi
      ;;
  esac
done

failed=false
fail() { echo "$1" >&2; failed=true; }

if [ "$feat" = true ]; then
  opt_out='or state "Not user-facing: <reason>" in the PR body'
  [ "$docs" = true ] || fail "a feature needs a docs change (site/content/docs, README.md or docs/manual.md), $opt_out"
  [ "$demo" = true ] || fail "a feature needs a new changelog/<slug>.md whose media is a recorded demo (media = \"demos/<video>\"), $opt_out"
fi
if [ "$breaking" = true ]; then
  [ "$marked" = true ] || fail "a breaking change needs a new changelog/<slug>.md with breaking = true (.agents/rules/changelog.md)"
  if [ "$guide" = false ] && ! says 'Migration:[*[:space:]]*[Nn]o action needed'; then
    fail 'a breaking change needs a migration guide (the entry'"'"'s docs = "<page under site/content>"), or "Migration: no action needed" in the PR body'
  fi
fi

[ "$failed" = false ]

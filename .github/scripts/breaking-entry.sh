#!/usr/bin/env bash
# Fails a breaking PR (from PR_TITLE and PR_BODY) that adds no changelog entry with `breaking = true`.
# stdin: the changelog files the PR adds, one path per line.
set -euo pipefail

if ! printf '%s\n' "${PR_TITLE:-}" | grep -qE '^[a-z]+(\([^)]*\))?!:' &&
  ! printf '%s\n' "${PR_BODY:-}" | grep -qE '^[*[:space:]-]*BREAKING[ -]CHANGE:'; then
  exit 0
fi

while IFS= read -r f || [ -n "$f" ]; do
  if [ -n "$f" ] && grep -q '^breaking = true' "$f"; then exit 0; fi
done

echo "a breaking change needs a new changelog/<slug>.md with breaking = true (.agents/rules/changelog.md)" >&2
exit 1

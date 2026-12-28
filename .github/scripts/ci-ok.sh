#!/usr/bin/env bash
# The required-check gate. Reads `toJSON(needs)` on stdin; the gates come from the environment:
# CHANGES_RESULT plus RUST, NIX, SITE, BUDGET, GUI (the `changes` job's outputs).
#
# Fails on a failed or cancelled job, and on a skipped job whose gate is on (`changes` broke, or a stray `if`).
set -euo pipefail

needs=$(cat)
bad=0
fail() { echo "ci-ok: $1" >&2; bad=1; }

[ "${CHANGES_RESULT:-}" = success ] || fail "changes job: ${CHANGES_RESULT:-missing}"

gate_for() {
  case "$1" in
    nix-gui-mac) [ "$NIX ${GUI:-false}" = "true true" ] && echo true || echo false ;;
    nix-*) echo "$NIX" ;;
    gui-mac) echo "${GUI:-false}" ;;
    docs-site) echo "${SITE:-false}" ;;
    rust-budget) echo "${BUDGET:-true}" ;;
    lint-config|test-mods|rust-*|rs-*|gui) echo "$RUST" ;;
    lint-docs|lint-skills|changes) echo true ;;
    *) echo true ;;
  esac
}

while IFS=$'\t' read -r job result; do
  case "$result" in
    success) ;;
    skipped)
      if [ "$(gate_for "$job")" = true ]; then fail "$job was skipped but its gate is on"; fi
      ;;
    *) fail "$job: $result" ;;
  esac
done < <(jq -r 'to_entries[] | [.key, .value.result] | @tsv' <<<"$needs")

exit "$bad"

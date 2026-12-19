#!/usr/bin/env bash
# The required-check gate. Reads `toJSON(needs)` on stdin; the gates come from the environment:
# CHANGES_RESULT plus RUST, TS, NIX, MACOS (the `changes` job's outputs).
#
# Fails on a failed or cancelled job. A skipped job passes only when its gate is off, so a job that
# was skipped because `changes` itself broke, or by a stray `if`, fails the gate.
set -euo pipefail

needs=$(cat)
bad=0
fail() { echo "ci-ok: $1" >&2; bad=1; }

[ "${CHANGES_RESULT:-}" = success ] || fail "changes job: ${CHANGES_RESULT:-missing}"

gate_for() {
  case "$1" in
    nix-*) echo "$NIX" ;;
    lint-config) [ "$RUST" = true ] || [ "$TS" = true ] && echo true || echo false ;;
    rust-*|rs-*|gui|gui-bench) echo "$RUST" ;;
    test-macos) echo "$MACOS" ;;
    typecheck|build|test-*) echo "$TS" ;;
    lint-oxlint) echo "$TS" ;;
    lint-skills|no-new-ts|changes) echo true ;;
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

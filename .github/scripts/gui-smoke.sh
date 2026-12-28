#!/usr/bin/env bash
# Opens the window against a real obd on a throwaway root (gui-live.sh) and fails unless it draws a frame and lists a workspace.
# Needs a display: a desktop session, or a headless compositor around it.
#
# Usage: gui-smoke.sh [obd-bin] [ob-gui-bin]
set -euo pipefail

here="$(dirname "${BASH_SOURCE[0]}")"
log="$(mktemp)"
trap 'rm -f "$log"' EXIT

# Holds the window open long enough for the list to arrive, then opens each listed workspace once and quits.
OB_GUI_BENCH=1 OB_GUI_IDLE_SECONDS=5 OB_GUI_VISIT_ROUNDS=1 "$here/gui-live.sh" "$@" 2>&1 | tee "$log"

grep -q '^first_frame_ms=' "$log" || { echo "gui-smoke: the window drew no frame" >&2; exit 1; }
grep -Eq '^visit_round=1 visits=[1-9]' "$log" || { echo "gui-smoke: the window listed no workspace" >&2; exit 1; }
echo "gui-smoke: ok"

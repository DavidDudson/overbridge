#!/usr/bin/env bash
# Measures a built ob-gui against a stub scenario in a headless compositor: time to the first frame, renders and CPU while
# idle, then CPU, renders and private memory for each round that opens every workspace. Needs what gui-shot.sh needs.
#
#   gui-bench.sh <ob-gui> [scenario] [idle-seconds] [visit-rounds]
#
# GUI_BENCH_SIZE sets the window size (default 1920x1080).
set -euo pipefail

bin=${1:?usage: gui-bench.sh <ob-gui> [scenario] [idle-seconds] [visit-rounds]}
scenario=${2:-many}
idle_seconds=${3:-10}
rounds=${4:-3}

icd=${OB_GUI_ICD:-$(ls /run/opengl-driver/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -1 || true)}
if [ -z "$icd" ] || [ ! -e "$icd" ]; then
  echo "gui-bench: no lavapipe ICD; set OB_GUI_ICD to lvp_icd.<arch>.json" >&2
  exit 1
fi
for tool in cage wlr-randr; do
  command -v "$tool" >/dev/null || { echo "gui-bench: $tool is not on PATH (use the dev shell)" >&2; exit 1; }
done
[ -x "$bin" ] || { echo "gui-bench: $bin is not built" >&2; exit 1; }

work=$(mktemp -d /tmp/obgb-XXXXXX) # short: the compositor socket lives here and a unix socket path holds 108 bytes
trap 'rm -rf "$work"' EXIT

export XDG_RUNTIME_DIR="$work" OVERBRIDGE_ROOT="$work"
chmod 700 "$work"
unset WAYLAND_DISPLAY DISPLAY
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
export VK_ICD_FILENAMES="$icd" VK_DRIVER_FILES="$icd"
# Lavapipe on the calling thread: its worker threads spin on idle cores, so the CPU figures would follow the machine's load.
export LP_NUM_THREADS="${LP_NUM_THREADS:-0}"
export OB_GUI_STUB="$scenario" OB_GUI_BENCH=1 OB_GUI_LOG=warn OB_GUI_IDLE_SECONDS="$idle_seconds" OB_GUI_VISIT_ROUNDS="$rounds"
export GUI_BENCH_BIN="$(realpath "$bin")" GUI_BENCH_LOG="$work/ob-gui.log" GUI_BENCH_SIZE="${GUI_BENCH_SIZE:-1920x1080}"

# shellcheck disable=SC2016 # expands inside the compositor
cage -- bash -c '
  wlr-randr --output "$(wlr-randr | head -1 | cut -d" " -f1)" --custom-mode "$GUI_BENCH_SIZE" >/dev/null 2>&1 || true
  exec "$GUI_BENCH_BIN" 2>"$GUI_BENCH_LOG"
' || {
  status=$?
  cat "$GUI_BENCH_LOG" >&2
  echo "gui-bench: ob-gui exited $status" >&2
  exit "$status"
}
grep -E '^(theme_load_ms|first_frame_ms|idle_|build_p95_us|visit_round)' "$work/ob-gui.log" ||
  { cat "$work/ob-gui.log" >&2; echo "gui-bench: no figures" >&2; exit 1; }

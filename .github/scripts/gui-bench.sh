#!/usr/bin/env bash
# Measures a built ob-gui against a stub scenario in a headless compositor: time to the first frame, renders and CPU while
# idle, then CPU, renders and private memory for each round that opens every workspace. The `bench` scenario adds memory per
# shell pane, a blinking focused cursor and the other screens. Needs what gui-shot.sh needs.
#
#   gui-bench.sh <ob-gui> [scenario] [idle-seconds] [visit-rounds]
#
# GUI_BENCH_SIZE sets the window size (default 1920x1080).
# GUI_BENCH_STARTS sets how many launches the first frame is timed over (default 5): it follows the machine's load.
# GUI_BENCH_GPU=1 renders on the machine's own Vulkan driver in place of lavapipe.
# GUI_BENCH_HOST is the session host the `bench` scenario's panes use (default: the ob-pty example beside the binary).
set -euo pipefail

bin=${1:?usage: gui-bench.sh <ob-gui> [scenario] [idle-seconds] [visit-rounds]}
scenario=${2:-bench}
idle_seconds=${3:-10}
rounds=${4:-3}

starts=${GUI_BENCH_STARTS:-5}
gpu=${GUI_BENCH_GPU:-0}
host=${GUI_BENCH_HOST:-$(dirname "$bin")/examples/session_host}

icd=${OB_GUI_ICD:-$(ls /run/opengl-driver/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -1 || true)}
if [ "$gpu" != 1 ] && { [ -z "$icd" ] || [ ! -e "$icd" ]; }; then
  echo "gui-bench: no lavapipe ICD; set OB_GUI_ICD to lvp_icd.<arch>.json" >&2
  exit 1
fi
for tool in cage wlr-randr wtype; do
  command -v "$tool" >/dev/null || { echo "gui-bench: $tool is not on PATH (use the dev shell)" >&2; exit 1; }
done
[ -x "$bin" ] || { echo "gui-bench: $bin is not built" >&2; exit 1; }

work=$(mktemp -d /tmp/obgb-XXXXXX) # short: the compositor socket lives here and a unix socket path holds 108 bytes
host_pid=
trap '[ -z "$host_pid" ] || kill "$host_pid" 2>/dev/null || true; rm -rf "$work"' EXIT

export XDG_RUNTIME_DIR="$work" OVERBRIDGE_ROOT="$work"
chmod 700 "$work"
unset WAYLAND_DISPLAY DISPLAY
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1
# a hardware client needs a compositor that takes its buffers, so the GPU run lets wlroots pick its renderer
[ "$gpu" = 1 ] || export WLR_RENDERER=pixman
[ "$gpu" = 1 ] || export VK_ICD_FILENAMES="$icd" VK_DRIVER_FILES="$icd"
# Lavapipe on the calling thread: its worker threads spin on idle cores, so the CPU figures would follow the machine's load.
export LP_NUM_THREADS="${LP_NUM_THREADS:-0}"
# the GPU run reads the adapter from the log
case "$gpu:${OB_GUI_LOG:-}" in
  1:debug | 1:trace) ;;
  1:*) OB_GUI_LOG=info ;;
esac
export OB_GUI_STUB="$scenario" OB_GUI_BENCH=1 OB_GUI_LOG="${OB_GUI_LOG:-warn}" OB_GUI_IDLE_SECONDS="$idle_seconds" OB_GUI_VISIT_ROUNDS="$rounds"
export GUI_BENCH_BIN="$(realpath "$bin")" GUI_BENCH_LOG="$work/ob-gui.log" GUI_BENCH_SIZE="${GUI_BENCH_SIZE:-1920x1080}"

if [ "$scenario" = bench ]; then
  [ -x "$host" ] || { echo "gui-bench: $host is not built (cargo build --release -p ob-pty --example session_host)" >&2; exit 1; }
  "$host" "$work/.overbridge/session.sock" &
  host_pid=$!
  for _ in $(seq 100); do
    [ -S "$work/.overbridge/session.sock" ] && break
    sleep 0.05
  done
  [ -S "$work/.overbridge/session.sock" ] || { echo "gui-bench: the session host did not start" >&2; exit 1; }
fi

run() {
  # shellcheck disable=SC2016 # expands inside the compositor
  cage -- bash -c '
    wlr-randr --output "$(wlr-randr | head -1 | cut -d" " -f1)" --custom-mode "$GUI_BENCH_SIZE" >/dev/null 2>&1 || true
    # a headless seat has no keyboard, and without one the window is never active: no focused cursor to blink
    wtype -s 3600000 -k Shift_L >/dev/null 2>&1 &
    keyboard=$!
    status=0
    "$GUI_BENCH_BIN" 2>"$GUI_BENCH_LOG" || status=$?
    kill "$keyboard" 2>/dev/null || true
    exit "$status"
  ' || {
    status=$?
    cat "$GUI_BENCH_LOG" >&2
    echo "gui-bench: ob-gui exited $status" >&2
    exit "$status"
  }
}

first_frames=()
for _ in $(seq "$starts"); do
  OB_GUI_EXIT=1 run
  first_frames+=("$(sed -n 's/^first_frame_ms=//p' "$GUI_BENCH_LOG")")
done
printf '%s\n' "${first_frames[@]}" | sort -g |
  awk '{ ms[NR] = $1 } END { if (NR) printf "first_frame_min_ms=%s\nfirst_frame_median_ms=%s\n", ms[1], ms[int((NR + 1) / 2)] }'

run
if [ "$gpu" = 1 ]; then
  adapter=$(sed -n 's/.*Selected GPU adapter: //p' "$work/ob-gui.log" | head -1)
  case "$adapter" in
    '' | *llvmpipe*) echo "gui-bench: no hardware adapter drew the window (${adapter:-none named})" >&2; exit 1 ;;
  esac
  echo "gpu_adapter=$adapter"
fi
grep -E '^(theme_load_ms|first_frame_ms|idle_|build_p95_us|visit_round|terminals=|cursor_idle|screen=)' "$work/ob-gui.log" ||
  { cat "$work/ob-gui.log" >&2; echo "gui-bench: no figures" >&2; exit 1; }
# a phase that never happened must not read as a cheap one
[ "$scenario" != bench ] ||
  { grep -q '^terminals=8 live=8 ' "$work/ob-gui.log" && grep -q '^cursor_idle_renders=[1-9]' "$work/ob-gui.log"; } ||
  { echo "gui-bench: the panes were not all live, or no cursor blinked" >&2; exit 1; }

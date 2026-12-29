#!/usr/bin/env bash
# Renders the window against a stub scenario inside a headless Wayland compositor and saves a PNG, so no display is needed and
# CI can do it too. Needs cage, grim and wlr-randr on PATH (the dev shell has them) and a Vulkan driver: lavapipe, the CPU one, so
# the pixels do not depend on a GPU (OB_GUI_ICD names its ICD json; /run/opengl-driver on NixOS has one).
#
#   gui-shot.sh <scenario> <out.png> [WIDTHxHEIGHT] [path to ob-gui]
#
# GUI_SHOT_STEPS names a step file (move, click, drag, scroll, type, key, shot; see crates/ob-gui-drive). Its steps play against
# the window before the picture, which then shows the cursor. They need wtype and ob-gui-drive (GUI_SHOT_DRIVE, or the one built
# beside ob-gui). A `shot NAME` step writes NAME.png beside <out.png>.
#
# GUI_SHOT_RECORD=<file.mp4> records the window with wf-recorder while the steps play.
#
# The stub daemon is in-process and the window touches no real server, repo or agent.
set -euo pipefail

scenario=${1:?usage: gui-shot.sh <scenario> <out.png> [WIDTHxHEIGHT] [ob-gui]}
out=${2:?usage: gui-shot.sh <scenario> <out.png> [WIDTHxHEIGHT] [ob-gui]}
size=${3:-1280x720}
bin=${4:-target/debug/ob-gui}

icd=${OB_GUI_ICD:-$(ls /run/opengl-driver/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -1 || true)}
if [ -z "$icd" ] || [ ! -e "$icd" ]; then
  echo "gui-shot: no lavapipe ICD; set OB_GUI_ICD to lvp_icd.<arch>.json" >&2
  exit 1
fi
for tool in cage grim wlr-randr; do
  command -v "$tool" >/dev/null || { echo "gui-shot: $tool is not on PATH (use the dev shell)" >&2; exit 1; }
done
[ -x "$bin" ] || { echo "gui-shot: $bin is not built; run cargo build -p ob-gui" >&2; exit 1; }

steps=${GUI_SHOT_STEPS:-}
drive=${GUI_SHOT_DRIVE:-$(dirname "$bin")/ob-gui-drive}
if [ -n "$steps" ]; then
  [ -r "$steps" ] || { echo "gui-shot: cannot read the step file $steps" >&2; exit 1; }
  command -v wtype >/dev/null || { echo "gui-shot: wtype is not on PATH (use the dev shell)" >&2; exit 1; }
  [ -x "$drive" ] || { echo "gui-shot: $drive is not built; run cargo build -p ob-gui-drive" >&2; exit 1; }
  steps=$(realpath "$steps")
  drive=$(realpath "$drive")
fi

record=${GUI_SHOT_RECORD:-}
if [ -n "$record" ]; then
  command -v wf-recorder >/dev/null || { echo "gui-shot: wf-recorder is not on PATH (use the dev shell)" >&2; exit 1; }
  record=$(realpath -m "$record")
fi

work=$(mktemp -d /tmp/obgs-XXXXXX) # short: the compositor socket lives here and a unix socket path holds 108 bytes
trap 'rm -rf "$work"' EXIT
out=$(realpath -m "$out")
mkdir -p "$(dirname "$out")"

# What runs inside the compositor: start the window, wait for its first frame, let it settle, take the picture, stop it.
cat >"$work/inside.sh" <<'INSIDE'
#!/usr/bin/env bash
set -euo pipefail
output=$(wlr-randr | head -1 | cut -d' ' -f1)
wlr-randr --output "$output" --custom-mode "$GUI_SHOT_SIZE" >/dev/null 2>&1 || true
"$GUI_SHOT_BIN" 2>"$GUI_SHOT_LOG" &
window=$!
for _ in $(seq 1 300); do
  grep -q first_frame_ms "$GUI_SHOT_LOG" 2>/dev/null && break
  kill -0 "$window" 2>/dev/null || { cat "$GUI_SHOT_LOG" >&2; exit 1; }
  sleep 0.1
done
sleep "$GUI_SHOT_SETTLE"
if grep 'failed to load font' "$GUI_SHOT_LOG" >&2; then
  echo "gui-shot: the window asked for a font it does not have" >&2
  kill "$window" 2>/dev/null || true
  exit 1
fi
recorder=
if [ -n "$GUI_SHOT_RECORD" ]; then
  wf-recorder -D -r 30 -c libx264 -x yuv420p -p crf=30 -f "$GUI_SHOT_RECORD" >"$GUI_SHOT_LOG.rec" 2>&1 &
  recorder=$!
  sleep 1 # nothing tells when the first frame is taken
  kill -0 "$recorder" 2>/dev/null || { cat "$GUI_SHOT_LOG.rec" >&2; exit 1; }
fi
stop_recording() {
  [ -n "$recorder" ] || return 0
  sleep 1
  kill -INT "$recorder"
  wait "$recorder" || { cat "$GUI_SHOT_LOG.rec" >&2; return 1; }
}
cursor=()
if [ -n "$GUI_SHOT_STEPS" ]; then
  "$GUI_SHOT_DRIVE" "$GUI_SHOT_STEPS" "$GUI_SHOT_SIZE" "$GUI_SHOT_LOG" "$(dirname "$GUI_SHOT_OUT")" || {
    status=$?
    grim -c "$GUI_SHOT_OUT" || true # the last frame says where it stopped
    stop_recording || true
    kill "$window" 2>/dev/null || true
    exit "$status"
  }
  cursor=(-c)
fi
grim "${cursor[@]}" "$GUI_SHOT_OUT"
stop_recording
kill "$window" 2>/dev/null || true
INSIDE
chmod +x "$work/inside.sh"

export XDG_RUNTIME_DIR="$work"
chmod 700 "$work"
unset WAYLAND_DISPLAY DISPLAY
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
export VK_ICD_FILENAMES="$icd" VK_DRIVER_FILES="$icd"
# A root of its own, so a saved layout or a real session never reaches the picture.
export OVERBRIDGE_ROOT="${GUI_SHOT_ROOT:-$work}"
# A decision needs obd's token file. In this throwaway root it holds a made-up one, which only the stub is ever sent.
if [ -z "${GUI_SHOT_ROOT:-}" ]; then
  mkdir -p "$work/.overbridge"
  echo stub >"$work/.overbridge/action-human-token"
fi
export OB_GUI_STUB="$scenario" OB_GUI_BENCH=1 OB_GUI_LOG=warn # the font check reads warnings
export GUI_SHOT_STEPS="$steps" GUI_SHOT_DRIVE="$drive"
[ -z "$steps" ] || export OB_GUI_FRAMES=1
export GUI_SHOT_SETTLE="${GUI_SHOT_SETTLE:-1}" GUI_SHOT_SIZE="$size" GUI_SHOT_BIN="$(realpath "$bin")" GUI_SHOT_LOG="$work/ob-gui.log" GUI_SHOT_OUT="$out" GUI_SHOT_RECORD="$record"

cage -- "$work/inside.sh"
[ -s "$out" ] || { echo "gui-shot: no picture was written" >&2; exit 1; }
echo "gui-shot: $scenario $size -> $out"

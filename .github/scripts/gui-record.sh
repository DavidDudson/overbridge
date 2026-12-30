#!/usr/bin/env bash
# Records a scripted flow of the window on stub data: <name>.mp4 (H.264), <name>.gif and <name>.png (the last frame).
#
#   gui-record.sh [--check] <flow file> [out dir]
#
# --check plays the flow without recording: only its last frame is written, so a run needs no ffmpeg. CI runs every flow so.
# GUI_RECORD_BIN names the ob-gui to run.
#
# A flow file is a gui-shot.sh step file (see crates/ob-gui-drive) with header lines: `scenario NAME` and `size WxH`, and
# optionally `gif-fps`, `gif-width` and `gif-max-bytes`. A failed step keeps the last frame as <name>-failed.png.
# GUI_RECORD_SHOT replaces gui-shot.sh for the tests.
set -euo pipefail

die() {
  echo "gui-record: $*" >&2
  exit 1
}

check=
if [ "${1:-}" = --check ]; then
  check=1
  shift
fi
flow=${1:?usage: gui-record.sh [--check] <flow file> [out dir]}
outdir=${2:-target/gui-flows}
shot=${GUI_RECORD_SHOT:-$(dirname "${BASH_SOURCE[0]}")/gui-shot.sh}
[ -r "$flow" ] || die "cannot read the flow file $flow"
name=$(basename "$flow" .flow)

header() { sed -n "s/^[[:space:]]*$1[[:space:]]\{1,\}\([^[:space:]]*\)[[:space:]]*$/\1/p" "$flow" | tail -1; }
headers='^[[:space:]]*(scenario|size|gif-fps|gif-width|gif-max-bytes)([[:space:]]|$)'
extra=$(grep -E "$headers" "$flow" | grep -vE '^[[:space:]]*[a-z-]+[[:space:]]+[^[:space:]]+[[:space:]]*$' || true)
[ -z "$extra" ] || die "a header line takes one value: $extra"
scenario=$(header scenario)
size=$(header size)
fps=$(header gif-fps)
width=$(header gif-width)
max=$(header gif-max-bytes)
fps=${fps:-10} width=${width:-800} max=${max:-5242880}
[[ $scenario =~ ^[a-z0-9-]+$ ]] || die "$flow needs a line: scenario NAME"
[[ $size =~ ^[0-9]*[02468]x[0-9]*[02468]$ ]] || die "$flow needs a line: size WIDTHxHEIGHT, both even"
for number in "$fps" "$width" "$max"; do
  [[ $number =~ ^[1-9][0-9]*$ ]] || die "gif-fps, gif-width and gif-max-bytes take a number above zero"
done
[ -n "$check" ] || command -v ffmpeg >/dev/null || die "ffmpeg is not on PATH (use the dev shell)"

mkdir -p "$outdir"
video=$outdir/$name.mp4 gif=$outdir/$name.gif poster=$outdir/$name.png failed=$outdir/$name-failed.png
rm -f "$video" "$gif" "$poster" "$failed" # a failed run leaves nothing stale

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# the header lines become comments, so a step keeps its line number
sed -E "s/$headers/# &/" "$flow" >"$work/steps"

record=$work/raw.mp4
[ -z "$check" ] || record=

# the stub only: no root of the caller's reaches the window
env -u GUI_SHOT_ROOT GUI_SHOT_STEPS="$work/steps" GUI_SHOT_RECORD="$record" "$shot" "$scenario" "$poster" "$size" ${GUI_RECORD_BIN:+"$GUI_RECORD_BIN"} || {
  status=$?
  [ ! -f "$poster" ] || { mv "$poster" "$failed" && echo "gui-record: the last frame is $failed" >&2; }
  echo "gui-record: $flow failed" >&2
  exit "$status"
}
if [ -n "$check" ]; then
  echo "gui-record: $flow passed"
  exit 0
fi
[ -s "$work/raw.mp4" ] || die "nothing was recorded"

ffmpeg -v error -y -i "$work/raw.mp4" -c copy -an -movflags +faststart "$video"
ffmpeg -v error -y -i "$video" -vf "fps=$fps,scale=$width:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse" "$gif"
bytes=$(stat -c %s "$gif")
[ "$bytes" -le "$max" ] || die "$gif is $bytes bytes, over the $max byte limit"
echo "gui-record: $video $gif $poster"

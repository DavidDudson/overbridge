#!/usr/bin/env bash
# Feature demos: record them from stub data, keep the media on the `demos` release, and fetch it for the site build.
#
#   demo.sh record gui|tui <name>   play demos/<name>.sh headless; writes site/demos/<name>.toml and site/static/demos/
#   demo.sh publish <name>          upload that demo's media to the `demos` release
#   demo.sh fetch                   download every manifest's media and verify it
#   demo.sh gif <name>              target/demos/<name>.gif, for places that cannot play video (a release, a README)
#   demo.sh check                   every manifest is complete and no media is tracked by git
#
# Media never enters git: a manifest names it by content hash. DEMO_ROOT and DEMO_BASE_URL exist for the tests.
set -euo pipefail

root=${DEMO_ROOT:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)}
manifests=$root/site/demos
media=$root/site/static/demos
base=${DEMO_BASE_URL:-https://github.com/DavidDudson/overbridge/releases/download/demos}
max_bytes=${DEMO_MAX_BYTES:-5242880}

die() { echo "demo: $*" >&2; exit 1; }
value() { sed -n "s/^$2 = \"\\(.*\\)\"\$/\\1/p" "$1"; } # <manifest> <key>
digest() { sha256sum "$1" | cut -d' ' -f1; }
within_limit() {
  local size
  size=$(stat -c %s "$1")
  [ "$size" -le "$max_bytes" ] || die "${1##*/} is $size bytes, over the $max_bytes byte limit per file"
}
manifest_of() {
  [ -f "$manifests/$1.toml" ] || die "no site/demos/$1.toml; record it first"
  echo "$manifests/$1.toml"
}
# The file a manifest names for video or poster, refused unless it is a plain hashed name.
asset() {
  local name
  name=$(value "$1" "$2")
  [[ $name =~ ^[a-z0-9-]+-[0-9a-f]{8}\.(mp4|png)$ ]] || die "${1##*/}: bad $2 name '$name'"
  echo "$name"
}

check() {
  local m tracked
  for m in "$manifests"/*.toml; do
    [ -e "$m" ] || continue
    [ -n "$(value "$m" description)" ] || die "${m##*/}: no text description"
    asset "$m" video >/dev/null
    asset "$m" poster >/dev/null
  done
  tracked=$(git -C "$root" ls-files -- '*.mp4' '*.webm' '*.mov' '*.gif')
  [ -z "$tracked" ] || die "media is tracked by git; publish it to the demos release instead: $tracked"
  echo "demo: ok"
}

fetch() {
  local m key name want file
  check >/dev/null
  mkdir -p "$media"
  for m in "$manifests"/*.toml; do
    [ -e "$m" ] || continue
    for key in video poster; do
      name=$(asset "$m" "$key")
      want=$(value "$m" "${key}_sha256")
      file=$media/$name
      if [ ! -f "$file" ] || [ "$(digest "$file")" != "$want" ]; then
        curl -fsSL --retry 3 --max-time 120 --max-filesize "$max_bytes" -o "$file.part" "$base/$name" ||
          die "cannot download $name; run: just demo-publish $(basename "$m" .toml)"
        [ "$(digest "$file.part")" = "$want" ] || { rm -f "$file.part"; die "$name does not match the hash in ${m##*/}"; }
        mv "$file.part" "$file"
      fi
      within_limit "$file"
    done
  done
}

publish() {
  local m key name present
  m=$(manifest_of "$1")
  gh release view demos >/dev/null 2>&1 ||
    gh release create demos --prerelease --title "Demo media" --notes "Videos and posters the docs site embeds. Not a release of overbridge."
  present=$(gh release view demos --json assets --jq '.assets[].name')
  for key in video poster; do
    name=$(asset "$m" "$key")
    [ -f "$media/$name" ] || die "$name is not in site/static/demos; record it first"
    [ "$(digest "$media/$name")" = "$(value "$m" "${key}_sha256")" ] || die "$name does not match its manifest"
    within_limit "$media/$name"
    grep -qxF "$name" <<<"$present" || gh release upload demos "$media/$name"
  done
}

gif() {
  local video out
  video=$media/$(asset "$(manifest_of "$1")" video)
  out=$root/target/demos/$1.gif
  mkdir -p "${out%/*}"
  ffmpeg -v error -y -i "$video" -vf 'fps=8,scale=800:-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse' "$out"
  within_limit "$out"
  echo "demo: $out"
}

# Seeds throwaway repos and workspaces for a terminal demo: nothing of the user's, no network, no agent.
seed() {
  local r
  mkdir -p "$work/bin" "$work/src"
  ln -s "$(realpath "$ob")" "$work/bin/overbridge"
  printf '#!/bin/sh\nexit 1\n' >"$work/bin/gh"
  chmod +x "$work/bin/gh"
  printf '[user]\nname=Demo\nemail=demo@example.com\n[init]\ndefaultBranch=main\n' >"$GIT_CONFIG_GLOBAL"
  for r in webshop api; do
    git init -q "$work/src/$r"
    git -C "$work/src/$r" commit -q --allow-empty -m init
    "$work/bin/overbridge" repo add "$r" "$work/src/$r" >/dev/null
  done
}

# Runs inside `env -i`: nothing from the caller's environment (tokens, sessions, real roots) is there to show up.
stage() {
  local name=$1
  kind=$2 work=$3 ob=$4 gui=$5
  export HOME=$work/home XDG_RUNTIME_DIR=$work/run OVERBRIDGE_ROOT=$work/ws TMUX_TMPDIR=$work GIT_CONFIG_GLOBAL=$work/gitconfig
  export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
  mkdir -p "$HOME" "$XDG_RUNTIME_DIR" "$OVERBRIDGE_ROOT"
  chmod 700 "$XDG_RUNTIME_DIR"
  . "$root/demos/$name.sh"
  [ "$kind" = tui ] && seed
  export DEMO_NAME=$name DEMO_KIND=$kind DEMO_WORK=$work DEMO_GUI=$gui DEMO_SIZE=${size:-1280x720}
  cage -- bash "$root/.github/scripts/demo.sh" perform >"$work/cage.log" 2>&1 || { tail -40 "$work/cage.log" >&2; die "recording failed"; }
}

# Runs inside the compositor: open the window, record while the script plays, stop both.
perform() {
  local out app rec
  pause() { sleep "$1"; }
  press() { wtype "$@"; }
  type_text() { wtype -d 70 "$1"; }
  run() { type_text "$1"; wtype -k Return; }
  . "$root/demos/$DEMO_NAME.sh"
  out=$(wlr-randr | head -1 | cut -d' ' -f1)
  wlr-randr --output "$out" --custom-mode "$DEMO_SIZE" >/dev/null
  if [ "$DEMO_KIND" = gui ]; then
    OB_GUI_STUB=${scenario:-full} OB_GUI_BENCH=1 OB_GUI_LOG=warn "$DEMO_GUI" 2>"$DEMO_WORK/app.log" &
  else
    cd "$DEMO_WORK"
    PATH=$DEMO_WORK/bin:$PATH foot -c /dev/null -f monospace:size=15 -e env PS1='$ ' bash --norc --noprofile -i 2>"$DEMO_WORK/app.log" &
  fi
  app=$!
  if [ "$DEMO_KIND" = gui ]; then
    for _ in $(seq 1 300); do
      grep -q first_frame_ms "$DEMO_WORK/app.log" && break
      sleep 0.1
    done
  fi
  sleep 2
  kill -0 "$app" || { cat "$DEMO_WORK/app.log" >&2; exit 1; }
  wf-recorder -D -r 30 -c libx264 -x yuv420p -p crf=30 -f "$DEMO_WORK/raw.mp4" >"$DEMO_WORK/rec.log" 2>&1 &
  rec=$!
  sleep 1
  play
  sleep 1
  kill -INT "$rec"
  wait "$rec" || { cat "$DEMO_WORK/rec.log" >&2; exit 1; }
  kill "$app" 2>/dev/null || true
}

record() {
  local want=$1 name=$2 script work ob gui icd tool video poster
  [[ $name =~ ^[a-z0-9-]+$ ]] || die "name a demo with a-z, 0-9 and -"
  script=$root/demos/$name.sh
  [ -f "$script" ] || die "no demos/$name.sh"
  kind='' description=''
  . "$script"
  [ "$kind" = "$want" ] || die "demos/$name.sh is a '$kind' demo, not '$want'"
  [ -n "$description" ] || die "demos/$name.sh sets no description"
  [[ $description != *[\"\\]* && $description != *$'\n'* ]] || die "keep the description one line, without quotes or backslashes"
  for tool in cage wlr-randr wtype wf-recorder ffmpeg foot; do
    command -v "$tool" >/dev/null || die "$tool is not on PATH (use the dev shell)"
  done
  ob=$root/target/debug/ob gui=$root/target/debug/ob-gui
  icd=${OB_GUI_ICD:-$(ls /run/opengl-driver/share/vulkan/icd.d/lvp_icd*.json 2>/dev/null | head -1 || true)}
  [ -e "$icd" ] || die "no lavapipe ICD; set OB_GUI_ICD to lvp_icd.<arch>.json"
  work=$(mktemp -d /tmp/obdm-XXXXXX) # short: unix socket paths hold 108 bytes
  trap 'rm -rf "${work:-}"' EXIT
  env -i PATH="$PATH" LANG=C.UTF-8 LD_LIBRARY_PATH="${LD_LIBRARY_PATH:-}" XDG_DATA_DIRS="${XDG_DATA_DIRS:-}" \
    ${FONTCONFIG_FILE:+FONTCONFIG_FILE="$FONTCONFIG_FILE"} VK_ICD_FILENAMES="$icd" VK_DRIVER_FILES="$icd" \
    DEMO_ROOT="$root" bash "$root/.github/scripts/demo.sh" stage "$name" "$kind" "$work" "$ob" "$gui"
  [ -s "$work/raw.mp4" ] || die "nothing was recorded"

  ffmpeg -v error -y -i "$work/raw.mp4" -c copy -an -movflags +faststart "$work/video.mp4"
  ffmpeg -v error -y -ss "${poster_at:-2}" -i "$work/video.mp4" -frames:v 1 "$work/poster.png"
  within_limit "$work/video.mp4"
  within_limit "$work/poster.png"
  video=$name-$(digest "$work/video.mp4" | cut -c1-8).mp4
  poster=$name-$(digest "$work/poster.png" | cut -c1-8).png
  mkdir -p "$media" "$manifests"
  cp "$work/video.mp4" "$media/$video"
  cp "$work/poster.png" "$media/$poster"
  cat >"$manifests/$name.toml" <<EOF
description = "$description"
width = ${size%x*}
height = ${size#*x}
video = "$video"
video_sha256 = "$(digest "$media/$video")"
poster = "$poster"
poster_sha256 = "$(digest "$media/$poster")"
EOF
  echo "demo: recorded site/demos/$name.toml; publish it with: just demo-publish $name"
}

case ${1:-} in
  record) [ $# -eq 3 ] || die "usage: demo.sh record gui|tui <name>"; size=1280x720; record "$2" "$3" ;;
  publish) publish "${2:?usage: demo.sh publish <name>}" ;;
  fetch) fetch ;;
  gif) gif "${2:?usage: demo.sh gif <name>}" ;;
  check) check ;;
  stage) shift; stage "$@" ;;
  perform) perform ;;
  *) die "usage: demo.sh record|publish|fetch|gif|check" ;;
esac

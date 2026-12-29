#!/usr/bin/env bash
# Records a real Claude Code session, so it needs a logged-in `claude` and is not run by `just demo-tui`.
# In the dev shell: bash demos/cli-compact-work-row.sh, then just demo-publish cli-compact-work-row
set -euo pipefail

name=cli-compact-work-row
description="In Claude Code with compact-work, the row of a REPL script says why it ran and how many commands, reads and edits it made, with the failed command and the changed files under it."
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)

pane() { tmux -L obdemo capture-pane -p -t d; }

perform() {
  local out app rec
  out=$(wlr-randr | head -1 | cut -d' ' -f1)
  wlr-randr --output "$out" --custom-mode 1280x720 >/dev/null
  foot -c /dev/null -f monospace:size=15 -e tmux -L obdemo attach -t d &
  app=$!
  sleep 3
  wf-recorder -D -r 30 -c libx264 -x yuv420p -p crf=30 -f "$DEMO_WORK/raw.mp4" >"$DEMO_WORK/rec.log" 2>&1 &
  rec=$!
  sleep 2
  for ((i = 0; i < ${#prompt}; i++)); do
    tmux -L obdemo send-keys -t d -l "${prompt:i:1}"
    sleep 0.08
  done
  sleep 1
  tmux -L obdemo send-keys -t d Enter
  for _ in $(seq 1 120); do
    pane | grep -q ' tools' && break
    sleep 1
  done
  sleep 8
  pane >"$DEMO_WORK/last.txt"
  kill -INT "$rec"
  wait "$rec"
  kill "$app" 2>/dev/null || true
}

digest() { sha256sum "$1" | cut -d' ' -f1; }

record() {
  local work dir video poster
  work=$(mktemp -d /tmp/obdm-XXXXXX)
  trap "tmux -L obdemo kill-server 2>/dev/null || true; rm -rf '$work'" EXIT
  mkdir -p "$work/run" "$work/demo"
  chmod 700 "$work/run"
  dir=${DEMO_CWD:-$work/demo}
  printf 'one\ntwo\n' >"$dir/a.txt"
  rm -f "$dir/b.txt"
  cat >"$dir/demo.md" <<'EOF'
Call REPL once with description "Updating the row summary" and exactly this script:

await $`echo one; echo two`; await $`echo "error[E0425]: cannot find value summary" >&2; exit 101`.nothrow(); await edit("a.txt","one","1"); await write("b.txt","x\ny\n"); await file("a.txt").text()

Then finish with one short line.
EOF
  tmux -L obdemo new-session -d -s d -x 100 -y 30 -c "$dir" \
    env CLAUDE_CODE_HIDE_CWD=1 CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 claude --model sonnet \
    --setting-sources project,local --strict-mcp-config --permission-mode default --plugin-dir "$root/mods/compact-work" \
    --allowedTools REPL Poll Read Bash Write Edit
  tmux -L obdemo set -g status off
  sleep 8
  XDG_RUNTIME_DIR=$work/run WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
    DEMO_WORK=$work cage -- bash "$root/demos/$name.sh" perform >"$work/cage.log" 2>&1 || {
    tail -40 "$work/cage.log" >&2
    exit 1
  }
  cat "$work/last.txt"
  ffmpeg -v error -y -i "$work/raw.mp4" -c copy -an -movflags +faststart "$work/video.mp4"
  ffmpeg -v error -y -sseof -2 -i "$work/video.mp4" -frames:v 1 "$work/poster.png"
  video=$name-$(digest "$work/video.mp4" | cut -c1-8).mp4
  poster=$name-$(digest "$work/poster.png" | cut -c1-8).png
  mkdir -p "$root/site/static/demos" "$root/site/demos"
  cp "$work/video.mp4" "$root/site/static/demos/$video"
  cp "$work/poster.png" "$root/site/static/demos/$poster"
  cat >"$root/site/demos/$name.toml" <<EOF
description = "$description"
width = 1280
height = 720
video = "$video"
video_sha256 = "$(digest "$work/video.mp4")"
poster = "$poster"
poster_sha256 = "$(digest "$work/poster.png")"
EOF
}

prompt='Follow demo.md'
case ${1:-} in
  perform) perform ;;
  *) record ;;
esac

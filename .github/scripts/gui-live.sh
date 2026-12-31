#!/usr/bin/env bash
# Runs ob-gui against the real obd on a throwaway root: seeded state, agent and turn files, a gh shim that serves nothing and
# refuses writes, and no session host or network. Nothing outside the temp dir is read or written.
# Usage: gui-live.sh [obd-bin] [ob-gui-bin]
set -euo pipefail

repo="$(git rev-parse --show-toplevel)"
obd="${1:-$repo/target/debug/obd}"
gui="${2:-$repo/target/debug/ob-gui}"
input="$repo/proto/fixtures/gui-input/gui-sidebar.full.json"

root="$(mktemp -d /tmp/obgl-XXXXXX)"
meta="$root/.overbridge"
mkdir -p "$meta/agent" "$root/bin" "$root/home" "$root/xdg"

jq '.state' "$input" >"$meta/state.json"
# a seeded root is not a new install
echo '{"shown":true}' >"$meta/gui-welcome.json"
for ws in $(jq -r '.agents | keys[]' "$input"); do
  jq --arg ws "$ws" '.agents[$ws]' "$input" >"$meta/agent/$ws.json"
done
for ws in $(jq -r '.turns | keys[]' "$input"); do
  jq --arg ws "$ws" '.turns[$ws]' "$input" >"$meta/agent/$ws.turn.json"
done

cat >"$root/bin/gh" <<'SHIM'
#!/bin/sh
# Reads answer an empty list; every write is refused, so nothing reaches GitHub.
case "$*" in
  *"pr create"*|*"pr merge"*|*"pr edit"*|*"pr comment"*|*"pr review"*|*"api"*"-X"*|*"issue "*"create"*|*"push"*)
    echo "gui-live: gh write refused: $*" >&2; exit 1 ;;
esac
echo '[]'
SHIM
chmod +x "$root/bin/gh"

pid=""
cleanup() {
  # obd writes under the root until it has exited, and a leftover temp dir must not fail the run.
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$root" || true
}
trap cleanup EXIT

env -i PATH="$root/bin:$PATH" HOME="$root/home" XDG_RUNTIME_DIR="$root/xdg" \
  OVERBRIDGE_ROOT="$root" "$obd" serve >"$root/obd.log" 2>&1 &
pid=$!

sock="$meta/obd.sock"
for _ in $(seq 1 100); do
  [ -S "$sock" ] && break
  kill -0 "$pid" 2>/dev/null || { cat "$root/obd.log" >&2; echo "gui-live: obd exited" >&2; exit 1; }
  sleep 0.1
done
[ -S "$sock" ] || { cat "$root/obd.log" >&2; echo "gui-live: no socket at $sock" >&2; exit 1; }

echo "gui-live: obd on $sock (root $root)" >&2
OVERBRIDGE_ROOT="$root" OB_GUI_SOCKET="$sock" HOME="$root/home" "$gui" &
window=$!
# Stopping this script (the shot script does) closes the window too.
trap 'kill "$window" 2>/dev/null || true' TERM INT
wait "$window"

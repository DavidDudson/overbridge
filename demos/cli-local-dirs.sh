# A terminal demo: a folder in guard.local-dirs, read only by a local-dir workspace. `just demo-tui cli-local-dirs`.
kind=tui
description="In a terminal, the guard refuses a normal workspace reading a folder listed in guard.local-dirs and lets a local-dir workspace read it."
poster_at_seconds=16

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge" "$OVERBRIDGE_ROOT/shop" "$OVERBRIDGE_ROOT/usage" "$HOME/notes"
  echo 'trip plan' >"$HOME/notes/trip.md"
  printf 'guard:\n  local-dirs: ["~/notes"]\n' >"$OVERBRIDGE_ROOT/config.yml"
  printf '{"version":1,"workspaces":{"shop":{"repos":{}},"usage":{"repos":{},"localDir":true}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  ln -sf "$root/target/debug/ob-hook" "$DEMO_WORK/bin/ob-hook"
  printf '#!/bin/sh\ncd "$OVERBRIDGE_ROOT/$1" && printf '\''{"hook_event_name":"PreToolUse","tool_name":"Read","session_id":"s1","cwd":"%%s","tool_input":{"file_path":"%%s"}}'\'' "$PWD" "$HOME/notes/trip.md" | OVERBRIDGE_NO_SERVER=1 OVERBRIDGE_NAME="$1" ob-hook guard && echo allowed\n' >"$DEMO_WORK/bin/agent-reads-notes"
  chmod +x "$DEMO_WORK/bin/agent-reads-notes"
  pause 2
  run " clear"
  pause 1
  run "agent-reads-notes shop"
  pause 8
  run "agent-reads-notes usage"
  pause 8
}

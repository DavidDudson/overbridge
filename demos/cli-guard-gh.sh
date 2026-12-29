# A terminal demo: the next-major guard refusing direct GitHub calls. `just demo-tui cli-guard-gh`.
kind=tui
description="In a terminal, the guard refuses an agent's gh pr view and a curl to api.github.com, naming the overbridge command, and lets gh stack view run."
poster_at_seconds=20

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge" "$OVERBRIDGE_ROOT/shop"
  printf '{"version":1,"workspaces":{"shop":{"repos":{}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  ln -sf "$root/target/debug/ob-hook" "$DEMO_WORK/bin/ob-hook"
  printf '#!/bin/sh\ncd "$OVERBRIDGE_ROOT/shop" && printf '\''{"hook_event_name":"PreToolUse","tool_name":"Bash","session_id":"s1","cwd":"%%s","tool_input":{"command":"%%s"}}'\'' "$PWD" "$1" | OVERBRIDGE_NEXT=1 OVERBRIDGE_NO_SERVER=1 OVERBRIDGE_NAME=shop ob-hook guard && echo allowed\n' >"$DEMO_WORK/bin/agent"
  chmod +x "$DEMO_WORK/bin/agent"
  pause 2
  run " clear; agent 'gh pr view 7'"
  pause 6
  run "agent 'curl https://api.github.com/repos/acme/shop'"
  pause 6
  run "agent 'gh stack view'"
  pause 8
}

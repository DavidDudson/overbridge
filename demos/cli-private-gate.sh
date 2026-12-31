# A terminal demo: the next-major guard refusing a private term in a public write. `just demo-tui cli-private-gate`.
kind=tui
description="In a terminal, the guard refuses an agent's public comment that names a configured private term, and lets the reworded comment through."
poster_at_seconds=12

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge" "$OVERBRIDGE_ROOT/shop"
  printf '{"version":1,"workspaces":{"shop":{"repos":{}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  printf 'private:\n  terms: [Initech]\n' >"$OVERBRIDGE_ROOT/config.yml"
  ln -sf "$root/target/debug/ob-hook" "$DEMO_WORK/bin/ob-hook"
  printf '#!/bin/sh\ncd "$OVERBRIDGE_ROOT/shop" && printf '\''{"hook_event_name":"PreToolUse","tool_name":"mcp__github__add_issue_comment","session_id":"s1","cwd":"%%s","tool_input":{"owner":"example-user-000","repo":"public-demo","body":"%%s"}}'\'' "$PWD" "$1" | OVERBRIDGE_NEXT=1 OVERBRIDGE_NO_SERVER=1 OVERBRIDGE_NAME=shop ob-hook guard && echo posted\n' >"$DEMO_WORK/bin/comment"
  chmod +x "$DEMO_WORK/bin/comment"
  pause 2
  run " clear; comment 'rollout notes for Initech'"
  pause 9
  run "comment 'rollout notes for the customer'"
  pause 7
}

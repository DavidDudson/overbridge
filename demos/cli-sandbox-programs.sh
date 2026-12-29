# A terminal demo: a throwaway policy and three agent calls fed to the hook. `just demo-tui cli-sandbox-programs`.
kind=tui
description="In a terminal, a sandbox rule limited to gh lets it reach api.github.com while curl and the command find -exec runs are recorded as would-prompt."
poster_at_seconds=25

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge" "$OVERBRIDGE_ROOT/shop"
  printf 'sandbox:\n  rules:\n    - { id: gh-api, kind: net, match: [api.github.com], programs: [gh], action: allow }\n' >>"$OVERBRIDGE_ROOT/config.yml"
  printf '{"version":1,"workspaces":{"shop":{"repos":{}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  ln -sf "$root/target/debug/ob-hook" "$DEMO_WORK/bin/ob-hook"
  printf '#!/bin/sh\ncd "$OVERBRIDGE_ROOT/shop" && printf '\''{"hook_event_name":"PreToolUse","tool_name":"Bash","session_id":"s1","cwd":"%%s","tool_input":{"command":"%%s"}}'\'' "$PWD" "$1" | OVERBRIDGE_NO_SERVER=1 OVERBRIDGE_NAME=shop ob-hook >/dev/null\n' >"$DEMO_WORK/bin/agent"
  chmod +x "$DEMO_WORK/bin/agent"
  printf '%s\n' 'gh api user' 'curl https://api.github.com/user' 'find . -exec shred {} +' >"$DEMO_WORK/agent-ran.txt"
  while IFS= read -r call; do
    PATH=$DEMO_WORK/bin:$PATH "$DEMO_WORK/bin/agent" "$call" </dev/null
  done <"$DEMO_WORK/agent-ran.txt"
  pause 2
  run " clear; grep -A2 sandbox: ws/config.yml"
  pause 5
  run "cat agent-ran.txt"
  pause 4
  run "overbridge sandbox events"
  pause 8
}

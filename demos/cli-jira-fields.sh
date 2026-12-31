# A terminal demo: a stub Jira on 127.0.0.1. `just demo-tui cli-jira-fields`.
kind=tui
description="In a terminal, claiming a Jira ticket fills its blank priority and team fields and adds the configured label."
poster_at_seconds=35

play() {
  printf '#!/bin/sh\necho %s\n' "'{\"key\":\"PROJ-1\",\"fields\":{\"summary\":\"Cart total is wrong\"}}'" >"$DEMO_WORK/bin/jira"
  printf '#!/bin/sh\nexit 0\n' >"$DEMO_WORK/bin/claude"
  chmod +x "$DEMO_WORK/bin/jira" "$DEMO_WORK/bin/claude"
  ln -s "$DEMO_ROOT/target/debug/obd" "$DEMO_WORK/bin/obd"
  mkdir -p "$HOME/.config/.jira" "$HOME/.claude/skills/gh-stack"
  touch "$HOME/.claude/skills/gh-stack/SKILL.md"
  printf 'server: http://127.0.0.1:8932\nlogin: demo@example.com\n' >"$HOME/.config/.jira/.config.yml"
  cat >"$DEMO_WORK/ws/config.yml" <<'YML'
reap: false
defaults:
  project-management:
    name: jira
    project: PROJ
    sync:
      assign: true
      labels: [agent]
      fields:
        priority: {name: High}
        customfield_1: Payments
      status:
        in-progress: In Progress
        in-review: In Review
YML
  python3 -I "$DEMO_ROOT/demos/jira-stub.py" 8932 "$DEMO_WORK/ticket.txt" &
  stub=$!
  trap 'kill "$stub" 2>/dev/null || true; "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  pause 1
  run " export JIRA_API_TOKEN=stub && clear"
  pause 2
  run "cat ticket.txt"
  pause 4
  run "overbridge start webshop PROJ-1"
  pause 5
  run "overbridge server restart"
  pause 8
  run "clear; cat ticket.txt"
  pause 6
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
  kill "$stub" 2>/dev/null || true
}

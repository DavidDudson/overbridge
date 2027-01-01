# A terminal demo: a stub jira on PATH. `just demo-tui cli-jira-workspace-title`.
kind=tui
description="In a terminal, a project sets project-management.workspace to {title} and overbridge start names the workspace from the Jira ticket title."
poster_at_seconds=12

play() {
  printf '#!/bin/sh\necho %s\n' "'{\"key\":\"PROJ-1\",\"fields\":{\"summary\":\"Cart total is wrong\"}}'" >"$DEMO_WORK/bin/jira"
  printf '#!/bin/sh\nexit 0\n' >"$DEMO_WORK/bin/claude"
  chmod +x "$DEMO_WORK/bin/jira" "$DEMO_WORK/bin/claude"
  ln -s "$DEMO_ROOT/target/debug/obd" "$DEMO_WORK/bin/obd"
  mkdir -p "$HOME/.claude/skills/gh-stack"
  touch "$HOME/.claude/skills/gh-stack/SKILL.md"
  cat >"$DEMO_WORK/ws/config.yml" <<'YML'
reap: false
defaults:
  project-management:
    name: jira
    project: PROJ
    workspace: "{title}"
YML
  trap '"$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  pause 2
  run " clear; cat ws/config.yml"
  pause 4
  run "overbridge start webshop PROJ-1"
  pause 6
  run "overbridge status --all"
  pause 6
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

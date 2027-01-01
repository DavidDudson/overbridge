# A terminal demo: real commands against throwaway repos. `just demo-tui cli-cron-schedules`.
kind=tui
description="In a terminal, a schedule in config.yml comes due, overbridge schedule tick acts on it and overbridge automation lists what happened."
poster_at_seconds=92
export OVERBRIDGE_HOOK_BIN=/bin/true

play() {
  mkdir -p "$DEMO_WORK/home/.claude/skills/gh-stack"
  printf '%s\n' '---' 'name: gh-stack' 'description: Stacked PRs.' '---' >"$DEMO_WORK/home/.claude/skills/gh-stack/SKILL.md"
  printf '#!/bin/sh\nexit 0\n' >"$DEMO_WORK/bin/claude"
  chmod +x "$DEMO_WORK/bin/claude"
  ln -sf "$(dirname "$(readlink -f "$DEMO_WORK/bin/overbridge")")/obd" "$DEMO_WORK/bin/obd"
  trap '"$DEMO_WORK/bin/overbridge" rm --force "$(ls "$DEMO_WORK/ws" | grep -m1 ^sched-)" >/dev/null 2>&1 || true; "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  printf '%s\n' 'reap: false' 'schedules:' '  jobs:' '    audit:' '      cron: "* * * * *"' '      repo: webshop' '      task: Audit the dependencies' >"$DEMO_WORK/ws/config.yml"
  pause 2
  run " clear; cat ws/config.yml"
  pause 4
  run "overbridge config check"
  pause 3
  run "overbridge schedule tick"
  pause 62
  run "overbridge schedule tick"
  pause 10
  run "overbridge automation"
  pause 6
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

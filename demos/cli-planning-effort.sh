# A terminal demo: a spike starts on a lower effort once a usage limit fills up. `just demo-tui cli-planning-effort`.
kind=tui
description="In a terminal, a spike starts on high effort while usage is low and on medium once the weekly limit fills up, and overbridge model says why."
poster_at_seconds=22

export OVERBRIDGE_HOOK_BIN=/bin/true

# the reading the statusline writes, with the given weekly percent
usage() {
  mkdir -p "$DEMO_WORK/ws/.overbridge"
  printf '{"at":%s,"weekly":{"pct":%s,"resetsAt":%s}}' "$(date +%s%3N)" "$1" "$(($(date +%s) + 86400))" >"$DEMO_WORK/ws/.overbridge/limits.json"
}

play() {
  # the server's reap pass would stop the recorder, which carries this root
  printf 'reap: false\nagent-roles:\n  planning:\n    effort: high\n    high-usage: { at: 75, effort: medium }\n' >"$DEMO_WORK/ws/config.yml"
  # the stub agent logs the effort it was started with and stays up
  cat >"$DEMO_WORK/bin/claude" <<STUB
#!/bin/sh
# only an agent launch carries --name; the plugin check and other probes just end
case " \$* " in *" --name "*) ;; *) exit 0 ;; esac
ws= effort=default
while [ \$# -gt 0 ]; do
  case \$1 in --name) ws=\$2 ;; --effort) effort=\$2 ;; esac
  shift
done
echo "\$ws started with effort \$effort" >>"$DEMO_WORK/agent.log"
exec sleep 600
STUB
  chmod +x "$DEMO_WORK/bin/claude"
  ln -sf "$(dirname "$(readlink -f "$DEMO_WORK/bin/overbridge")")/obd" "$DEMO_WORK/bin/obd"
  # a failed take still ends the daemon
  trap '"$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  # start refuses without the skill the overbridge skills depend on
  mkdir -p "$HOME/.claude/skills/gh-stack"
  touch "$HOME/.claude/skills/gh-stack/SKILL.md"
  usage 30
  pause 2
  run " clear; tail -4 ws/config.yml"
  pause 4
  run "overbridge start webshop --task spike-search --prompt 'Spike a search index'"
  pause 5
  run "tail -n 1 $DEMO_WORK/agent.log   # weekly limit 30% used"
  pause 4
  usage 82
  run "overbridge start webshop --task spike-cache --prompt 'Spike a page cache'"
  pause 5
  run "tail -n 1 $DEMO_WORK/agent.log   # weekly limit 82% used"
  pause 4
  run "overbridge model spike-cache"
  pause 5
  # a stub agent left running keeps the recorder from ending
  "$DEMO_WORK/bin/overbridge" rm spike-search --force >/dev/null 2>&1 || true
  "$DEMO_WORK/bin/overbridge" rm spike-cache --force >/dev/null 2>&1 || true
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

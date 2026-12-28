# A terminal demo on a machine with no tmux: a failing-CI task starts an ended agent again. `just demo-tui cli-watch-no-tmux`.
kind=tui
description="In a terminal on a machine with no tmux, a workspace's agent exits, the watch delivers a failing-CI task, and the agent starts again on the server with that task."
poster_at_seconds=39

# every folder that holds tmux leaves PATH, so the window's terminal finds none
PATH=$(tr : '\n' <<<"$PATH" | while read -r folder; do [ -x "$folder/tmux" ] || printf '%s:' "$folder"; done)
export PATH="${PATH%:}" OVERBRIDGE_HOOK_BIN=/bin/true

play() {
  # the server's reap pass would stop the recorder, which carries this root
  printf 'reap: false\n' >"$DEMO_WORK/ws/config.yml"
  # the stub agent logs its last argument and, when asked, records and exits as /exit does
  cat >"$DEMO_WORK/bin/claude" <<STUB
#!/bin/sh
for last; do :; done
echo "agent started: \$last" >>"$DEMO_WORK/agent.log"
while [ ! -f "$DEMO_WORK/exit" ]; do sleep 1; done
rm "$DEMO_WORK/exit"
mkdir -p "$DEMO_WORK/ws/.overbridge/agent"
echo '{"state":"end","reason":"prompt_input_exit"}' >"$DEMO_WORK/ws/.overbridge/agent/checkout-button.json"
STUB
  chmod +x "$DEMO_WORK/bin/claude"
  ln -sf "$(dirname "$(readlink -f "$DEMO_WORK/bin/overbridge")")/obd" "$DEMO_WORK/bin/obd"
  printf '%s' '{"entry":{"repo":"webshop","slug":"acme/webshop","branch":"checkout-button","pr":5,"ws":"checkout-button","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"fix the failing CI"}' >"$DEMO_WORK/task.json"
  # a failed take still ends the stub agent and the daemon
  trap 'touch "$DEMO_WORK/exit"; sleep 2; "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  pause 1
  run "command -v tmux || echo no tmux"
  pause 2
  run "overbridge new checkout-button -r webshop"
  pause 5
  run "touch $DEMO_WORK/exit   # the agent exits"
  pause 4
  run "overbridge watch effect deliver < $DEMO_WORK/task.json"
  pause 5
  run "tail -n 1 $DEMO_WORK/agent.log"
  pause 5
  run "overbridge rm checkout-button --force"
  pause 4
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

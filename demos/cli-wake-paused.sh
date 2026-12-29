# A terminal demo: a workspace paused to wait for its inbox starts its agent again when a check finishes. `just demo-tui cli-wake-paused`.
kind=tui
description="In a terminal, a workspace is paused until its inbox has news, its agent stops on the server, and a finished check starts it again."
poster_at_seconds=30

export OVERBRIDGE_HOOK_BIN=/bin/true

play() {
  # the server's reap pass would stop the recorder, which carries this root
  printf 'reap: false\n' >"$DEMO_WORK/ws/config.yml"
  # the stub agent logs its last argument and stays up
  cat >"$DEMO_WORK/bin/claude" <<STUB
#!/bin/sh
for last; do :; done
echo "agent started: \$last" >>"$DEMO_WORK/agent.log"
exec sleep 600
STUB
  chmod +x "$DEMO_WORK/bin/claude"
  ln -sf "$(dirname "$(readlink -f "$DEMO_WORK/bin/overbridge")")/obd" "$DEMO_WORK/bin/obd"
  # a failed take still ends the daemon
  trap '"$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  printf '{"events":[{"id":"e1","category":"check-result","priority":1,"atMs":%s,"summary":"checks passed","body":"checks passed"}]}' "$(date +%s000)" >"$DEMO_WORK/event.json"
  pause 1
  run "overbridge new checkout-button -r webshop"
  pause 5
  run "overbridge icebox checkout-button --wait-inbox"
  pause 6
  run "cp $DEMO_WORK/event.json $DEMO_WORK/ws/.overbridge/inbox/checkout-button.json   # a check finishes"
  pause 4
  run "echo '{\"ws\":\"checkout-button\"}' | overbridge watch effect inbox-wake"
  pause 6
  run "tail -n 1 $DEMO_WORK/agent.log"
  pause 6
  run "overbridge rm checkout-button --force"
  pause 4
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

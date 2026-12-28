# A terminal demo on a machine with no tmux: the agent runs on the server. `just demo-tui cli-no-tmux`.
kind=tui
description="In a terminal on a machine with no tmux, overbridge new starts the workspace's agent on the server, icebox stops it and thaw starts it again."
poster_at_seconds=14

# every folder that holds tmux leaves PATH, so the window's terminal finds none
PATH=$(tr : '\n' <<<"$PATH" | while read -r folder; do [ -x "$folder/tmux" ] || printf '%s:' "$folder"; done)
export PATH="${PATH%:}" OVERBRIDGE_HOOK_BIN=/bin/true

play() {
  # the server's reap pass would stop the recorder, which carries this root
  printf 'reap: false\n' >"$DEMO_WORK/ws/config.yml"
  printf '#!/bin/sh\nexec sleep 6172\n' >"$DEMO_WORK/bin/claude"
  chmod +x "$DEMO_WORK/bin/claude"
  ln -sf "$(dirname "$(readlink -f "$DEMO_WORK/bin/overbridge")")/obd" "$DEMO_WORK/bin/obd"
  pause 1
  run "command -v tmux || echo no tmux"
  pause 2
  run "overbridge new checkout-button -r webshop"
  pause 5
  run "overbridge icebox checkout-button"
  pause 5
  run "overbridge thaw checkout-button"
  pause 5
  run "overbridge rm checkout-button --force"
  pause 5
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

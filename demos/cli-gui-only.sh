# A terminal demo: the removed panes are refused and point at the window. `just demo-tui cli-gui-only`.
kind=tui
description="overbridge sidebar, top and up --fresh are refused and point at the window."
poster_at_seconds=10

export OVERBRIDGE_HOOK_BIN=/bin/true

play() {
  pause 1
  run "overbridge sidebar"
  pause 4
  run "overbridge top"
  pause 4
  run "overbridge up --fresh"
  pause 5
}

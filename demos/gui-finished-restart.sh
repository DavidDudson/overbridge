# A GUI demo: the window on the stub daemon. `just demo-gui gui-finished-restart`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=finished
description="The Finished screen on sample data. Start again asks before it recreates the workspace, and another workspace shows why it cannot start."
poster_at_seconds=5
export OB_GUI_FRAMES=1

drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 3
  drive 'move 367 118' 'click'
  pause 5
  press -k Escape
  pause 1
  press -k j
  pause 4
}

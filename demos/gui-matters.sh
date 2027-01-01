# A GUI demo: the Matters filter in the diff header. `just demo-gui gui-matters`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=matters
description="The full diff on sample data. Matters leaves out the change an agent judged routine and says why the other one matters; pressing it again brings everything back."
poster_at_seconds=8
export OB_GUI_FRAMES=1

# Plays its arguments as the lines of an ob-gui-drive step file.
drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  drive 'key alt+shift+d'
  pause 3
  drive 'move 253 63' 'click' 'move 640 600'
  pause 4
  drive 'move 253 63' 'click' 'move 640 600'
  pause 2.5
}

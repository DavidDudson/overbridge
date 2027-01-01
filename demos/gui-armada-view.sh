# A GUI demo: the Armada screen shows the diagram or the list. `just demo-gui gui-armada-view`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=armada-running
description="The Armada screen on sample data: the header's two icons switch between the dependency diagram and the item list, then the v key does the same."
poster_at_seconds=3
export OB_GUI_FRAMES=1

# Moves the pointer through the given steps, each a line of an ob-gui-drive step file.
drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  press -k F11
  pause 4
  drive 'move 468 63' 'click' 'move 700 660'
  pause 4
  drive 'move 429 63' 'click' 'move 700 660'
  pause 3
  press v
  pause 4
  press v
  pause 3
}

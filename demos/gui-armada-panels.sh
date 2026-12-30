# A GUI demo: the Armada screen's diagram and list are panels. `just demo-gui gui-armada-panels`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=armada-running
description="The Armada screen on sample data: the divider between the dependency diagram and the item list is dragged, the diagram is maximised and restored, then folded and unfolded."
poster_at_seconds=8
export OB_GUI_FRAMES=1

# Moves the pointer through the given steps, each a line of an ob-gui-drive step file.
drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  press -k F11
  pause 3
  drive 'move 900 405' 'drag 900 540'
  pause 4
  drive 'move 1228 138' 'click' 'move 700 660'
  pause 4
  drive 'move 1228 138' 'click' 'move 700 660'
  pause 3
  drive 'move 590 138' 'click' 'move 700 660'
  pause 4
  drive 'move 590 138' 'click' 'move 700 660'
  pause 3
}

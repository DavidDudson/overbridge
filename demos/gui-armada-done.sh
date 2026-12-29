# A GUI demo: the Armada screen hides done tickets until asked. `just demo-gui gui-armada-done`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=armada-running
description="The Armada screen on sample data: merged tickets are left out of the graph and the list until Show done is pressed, and Hide done puts them away again."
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
  pause 4
  drive 'move 720 63' 'click' 'move 700 660'
  pause 5
  drive 'move 720 63' 'click' 'move 700 660'
  pause 3
}

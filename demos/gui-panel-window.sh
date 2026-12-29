# A GUI demo: the artifacts panel in its own window. `just demo-gui gui-panel-window`.
# Needs ob-gui-drive built beside ob-gui to send the keys and clicks.
kind=gui
scenario=full
description="The overbridge window on sample data. The artifacts side opens beside the agent, moves to its own window, and returns to the column when that window closes."
poster_at_seconds=8
export OB_GUI_FRAMES=1

# Plays one line of an ob-gui-drive step file.
step() {
  printf '%s\n' "$1" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  step 'key alt+o'
  pause 3
  step $'move 1182 231\nclick'
  pause 4
  step $'move 1256 21\nclick'
  pause 3.5
}

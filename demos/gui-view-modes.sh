# A GUI demo: Cinema and Full on the artifacts side. `just demo-gui gui-view-modes`.
# Needs ob-gui-drive built beside ob-gui to send the keys.
kind=gui
scenario=full
description="The overbridge window on sample data. The artifacts side opens beside the agent, takes the whole split in Cinema, then the whole window in Full, and Esc brings the agent back."
poster_at_seconds=10
export OB_GUI_FRAMES=1

# Presses one key, as a line of an ob-gui-drive step file.
key() {
  printf 'key %s\n' "$1" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  key alt+o
  pause 3
  key shift+c
  pause 3
  key shift+f
  pause 3.5
  key Escape
  pause 2
}

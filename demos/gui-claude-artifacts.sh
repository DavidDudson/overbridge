# A GUI demo: claude.ai artifact links in the artifacts panel on the stub daemon. `just demo-gui gui-claude-artifacts`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=full
description="The overbridge window on sample data. Alt-O shows the workspace artifacts beside the agent, and the panel menu opens a published claude.ai page, with buttons to open it in the browser or copy its link."
poster_at_seconds=9
export OB_GUI_FRAMES=1

# Moves the pointer through the given steps, each a line of an ob-gui-drive step file.
drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  press -s 700 -M alt -k o -m alt
  pause 3
  drive 'move 1258 271' 'click'
  pause 3
  drive 'move 1088 514' 'click' 'move 640 650'
  pause 4
  press -s 700 -M alt -k o -m alt
  pause 1.5
}

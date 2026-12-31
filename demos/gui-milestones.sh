# A GUI demo: the milestone log beside the bell, on the stub daemon. `just demo-gui gui-milestones`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=full
description="The overbridge window on sample data. The signpost button beside the bell opens a log of pull requests opened, merged and approved, and reviews asked of you."
poster_at_seconds=6
export OB_GUI_FRAMES=1

drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  drive 'move 1040 20' 'click' 'move 700 600'
  pause 4
  drive 'move 600 400' 'click'
  pause 1.5
}

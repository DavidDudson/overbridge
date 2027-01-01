# A GUI demo: a push in the milestone log, on the stub daemon. `just demo-gui gui-milestone-pushed`.
# Needs ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=full
description="The overbridge window on sample data. The milestone log behind the signpost button lists a push to a pull request beside the other milestones."
poster_at_seconds=6
export OB_GUI_FRAMES=1

drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  pause 2
  drive 'move 1023 21' 'click' 'move 700 600'
  pause 5
  drive 'move 600 400' 'click'
  pause 1.5
}

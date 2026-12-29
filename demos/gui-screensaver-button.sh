# A GUI demo: the title bar button starts the screensaver. `just demo-gui gui-screensaver-button`.
kind=gui
scenario=full
description="The overbridge window on sample data. The moon button in the title bar starts the screensaver, and Escape brings the window back."
poster_at_seconds=2
export OB_GUI_FRAMES=1

play() {
  # wtype sends no pointer input
  printf '%s\n' 'move 640 400' 'wait 1000' 'move 1158 21' 'wait 1500' click 'wait 6000' 'key Escape' 'wait 2000' >"$DEMO_WORK/steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

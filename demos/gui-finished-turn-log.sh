# A GUI demo: the window on the stub daemon. `just demo-gui gui-finished-turn-log`.
kind=gui
scenario=finished
description="The Finished screen on sample data: opening the turn log, then one turn, then reading the whole turn."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-finished-turn-log.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

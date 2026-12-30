# A GUI demo: a failed check's places, on the stub daemon. `just demo-gui gui-check-problems`.
kind=gui
scenario=full
description="The overbridge window on sample data: a failed check lists each file, line and message. One click selects the line in the diff, another opens a file the diff does not hold."
poster_at_seconds=19
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-check-problems.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

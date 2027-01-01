# A GUI demo: opening a file from the diff. `just demo-gui gui-diff-open`.
kind=gui
scenario=full
description="The full diff on sample data. Each file heading has an Open button, and a right click on a line offers the editor or the IDE."
poster_at_seconds=11
export OB_GUI_FRAMES=1

play() {
  pause 2
  press -s 300 -M alt -M shift -s 300 -k d -s 100 -m shift -m alt
  # the pointer driver is the repo's own: the keyboard tool cannot right-click
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-diff-open.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

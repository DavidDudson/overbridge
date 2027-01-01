# A GUI demo: the window on the stub daemon. `just demo-gui gui-finished-diff`.
kind=gui
scenario=finished
description="A removed workspace's diff on sample data: the whole diff of each pull request, with a layer that cannot be read saying why."
poster_at_seconds=6
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-finished-diff.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

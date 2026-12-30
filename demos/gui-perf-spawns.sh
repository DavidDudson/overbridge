# A GUI demo: the window on the stub daemon. `just demo-gui gui-perf-spawns`.
kind=gui
scenario=perf
description="Sample data in the overbridge window: Perf graphs processes started per minute and lists them by program and caller."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-perf-spawns.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

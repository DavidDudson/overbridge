# A GUI demo: the window on the stub daemon. `just demo-gui gui-perf-overbridge`.
kind=gui
scenario=perf
description="Sample data in the overbridge window: Perf graphs the daemon's CPU and memory, then lists its routes and the CLI's commands with their run times."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-perf-overbridge.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-perf-flow-graphs`.
kind=gui
scenario=perf
description="Sample data in the overbridge window: Perf graphs cycle time and the time in each lifecycle stage, and narrows both to one repo or one stage."
poster_at_seconds=9
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-perf-flow-graphs.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

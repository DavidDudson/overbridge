# A GUI demo: the window on the stub daemon. `just demo-gui gui-perf-picks`.
kind=gui
scenario=perf
description="Sample data in the overbridge window: Perf shows how often the recommended option was picked, over all questions and by skill."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-perf-picks.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

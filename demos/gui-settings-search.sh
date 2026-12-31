# A GUI demo: search across Settings, on the stub daemon. `just demo-gui gui-settings-search`.
kind=gui
scenario=demo
description="The overbridge window on sample data: in Settings, / focuses the search box, typing stall-seconds shows that row, and its value is changed and saved from the results."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-search.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

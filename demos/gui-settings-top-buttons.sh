# A GUI demo: the Top buttons page in Settings, on the stub daemon. `just demo-gui gui-settings-top-buttons`.
kind=gui
scenario=demo
description="The overbridge window on sample data: on the Top buttons page one button is turned off, another is moved left, the preview follows, and the order is saved."
poster_at_seconds=11
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-top-buttons.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

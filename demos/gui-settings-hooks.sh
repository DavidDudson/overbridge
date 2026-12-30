# A GUI demo: the Hooks page of Settings, on the stub daemon. `just demo-gui gui-settings-hooks`.
kind=gui
scenario=demo
description="The overbridge window on sample data: the Hooks page of Settings shows each hook's command, and one hook is switched off and saved."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-hooks.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

# A GUI demo: the Mods page in Settings, on the stub daemon. `just demo-gui gui-mods`.
kind=gui
scenario=demo
description="The overbridge window on sample data: the Mods page in Settings lists each bundled and installed mod, one is switched off and saved."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-mods.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

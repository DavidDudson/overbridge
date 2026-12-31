# A GUI demo: the plain Settings pages, on the stub daemon. `just demo-gui gui-settings-simple-pages`.
kind=gui
scenario=demo
description="The overbridge window on sample data: in Settings, searching shows rows from the Stacking and Guard pages, and the stack depth is raised and saved."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-simple-pages.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

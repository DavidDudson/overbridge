# A GUI demo: the window on the stub daemon. `just demo-gui gui-armada-menu`.
kind=gui
scenario=armada-running
description="The overbridge window on sample data: right-clicking an armada opens a menu with pause, disband and remove, and disband and remove each say what happens to the workspaces before they do anything."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  # the pointer driver is the repo's own: the keyboard tool cannot right-click
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-armada-menu.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

# shellcheck shell=bash disable=SC2034
# A GUI demo: the Armada sidebar. `just demo-gui gui-armada-sidebar`.
kind=gui
scenario=armada-fleet
description="The overbridge window on sample data: the Armada sidebar lists armadas as cards in sections that fold, each with its pause, disband and remove menu."
poster_at_seconds=3
export OB_GUI_FRAMES=1

play() {
  # the pointer driver is the repo's own: the keyboard tool cannot right-click
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-armada-sidebar.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

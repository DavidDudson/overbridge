# shellcheck shell=bash disable=SC2034
# A GUI demo: the key changes side picks lines in the diff. `just demo-gui gui-key-changes`.
kind=gui
scenario=key-changes
description="The overbridge window on sample data: the Key changes side lists the most important changes, and picking one highlights its lines in the diff."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-key-changes.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

# A GUI demo: the workspace header's IDE button. `just demo-gui gui-open-ide`.
kind=gui
scenario=full
description="The header's Open in IDE button lists the workspace's repos with their IDEs. Picking one with no IDE says how to set it."
poster_at_seconds=10
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-open-ide.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

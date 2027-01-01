# A GUI demo: the window on the stub daemon. `just demo-gui gui-search`.
kind=gui
scenario=many
description="The overbridge window on sample data: Ctrl-K opens global search with the commands, typing lists matching workspaces in their own group, Enter opens one, and the next search starts with it under Recent."
poster_at_seconds=6
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-search.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

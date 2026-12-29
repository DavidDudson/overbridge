# A GUI demo: paused and iceboxed workspaces. `just demo-gui gui-paused-iceboxed`.
kind=gui
scenario=groups
description="The overbridge window on sample data with one workspace in every group: paused ones, which resume by themselves, are listed apart from iceboxed ones, which wait for you."
poster_at_seconds=5

play() {
  pause 2
  press -s 500 -k slash -s 300
  type_text "paused"
  pause 5
  press -k Escape
  pause 1
  press -s 500 -k slash -s 300
  type_text "iceboxed"
  pause 5
  press -k Escape
  pause 2
}

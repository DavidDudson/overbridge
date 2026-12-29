# A GUI demo: the window on the stub daemon. `just demo-gui gui-finished-facts`.
kind=gui
scenario=finished
description="The Finished screen on sample data: removed workspaces by day, and the picked one's ticket, PR size and cost."
poster_at_seconds=3

play() {
  pause 4
  press -k j
  pause 3
  press -k j
  pause 3
}

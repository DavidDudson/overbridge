# A GUI demo: the window on the stub daemon. `just demo-gui gui-finished-summary`.
kind=gui
scenario=finished
description="The Finished screen on sample data: the picked workspace's outcome, what shipped and what was left, with cost, checks and steps folded below."
poster_at_seconds=3

play() {
  pause 5
  press -k j
  pause 4
  press -k k
  pause 3
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-cost-totals`.
kind=gui
scenario=finished
description="The Finished screen on sample data: the picked workspace's CI cost, token cost, total cost and total time."
poster_at_seconds=3

play() {
  pause 4
  press -k j
  pause 3
  press -k k
  pause 3
}

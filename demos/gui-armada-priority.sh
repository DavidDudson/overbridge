# A GUI demo: the window on the stub daemon. `just demo-gui gui-armada-priority`.
kind=gui
scenario=armada-running
description="The Armada screen on sample data: the armada's priority in the header with buttons to raise or lower it, and each ticket card showing the effective value, armada first."
poster_at_seconds=4

play() {
  pause 2
  press -k F11
  pause 6
}

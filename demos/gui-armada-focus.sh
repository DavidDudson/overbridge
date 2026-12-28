# A GUI demo: the window on the stub daemon. `just demo-gui gui-armada-focus`.
kind=gui
scenario=armada-running
description="The Armada screen on sample data: the focus item drawn lime with a target icon and the word focus, on the graph, in the table and in the sidebar, with buttons to move or clear it."
poster_at_seconds=4

play() {
  pause 2
  press -k F11
  pause 6
}

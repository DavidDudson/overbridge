# A GUI demo: a workspace's proposals open as a side of the split. `just demo-gui gui-proposals-pane`.
kind=gui
scenario=demo
description="The overbridge window on sample data. The Proposals pane opens beside the agent with a proposed change drawn like the diff, which is approved after a confirmation."
poster_at_seconds=4

play() {
  pause 2
  press -M alt -s 300 -k p -s 100 -m alt
  pause 4
  press -s 300 -k a -s 300
  pause 2
  press -s 300 -k y -s 300
  pause 3
}

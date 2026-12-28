# A GUI demo: the artifacts side on the stub daemon. `just demo-gui gui-artifacts`.
kind=gui
scenario=full
description="The overbridge window on sample data. Pressing Alt-O shows the workspace artifacts beside the agent, one tab each."
poster_at_seconds=4

play() {
  pause 2
  press -M alt -k o -m alt
  pause 4
  press -M alt -k o -m alt
  pause 1.5
}

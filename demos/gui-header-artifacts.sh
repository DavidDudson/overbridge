# A GUI demo: the artifacts icon in the workspace header on the stub daemon. `just demo-gui gui-header-artifacts`.
kind=gui
scenario=full
description="The overbridge window on sample data. The artifacts icon sits in the workspace header and lights up while Alt-O shows the artifacts beside the agent."
poster_at_seconds=4

play() {
  pause 2
  press -M alt -k o -m alt
  pause 4
  press -M alt -k o -m alt
  pause 1.5
}

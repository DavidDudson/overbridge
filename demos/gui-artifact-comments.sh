# A GUI demo: commenting on an artifact, on the stub daemon. `just demo-gui gui-artifact-comments`.
kind=gui
scenario=full
description="The overbridge window on sample data. Alt-O shows the artifacts beside the agent, and c turns on picking a paragraph to comment on."
poster_at_seconds=9

play() {
  pause 2
  press -s 700 -M alt -k o -m alt
  pause 3
  press -s 700 -k c
  pause 5
  press -s 700 -k Escape
  pause 2
}

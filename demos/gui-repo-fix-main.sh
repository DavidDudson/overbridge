# A GUI demo: the window on the stub daemon. `just demo-gui gui-repo-fix-main`.
kind=gui
scenario=full
description="The Repos screen on sample data: a red default branch with an agent fixing it, and the buttons that stop the agent or open its workspace."
poster_at_seconds=5

play() {
  pause 2
  press -k F5
  pause 1
  press -k F5
  pause 7
}

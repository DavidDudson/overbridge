# A GUI demo: the window on the stub daemon. `just demo-gui gui-armada-cards`.
kind=gui
scenario=armada-running
description="The Armada screen on sample data: each ticket card lists its repo, workspace, agent state, steps and pull request with CI, review and merge state."
poster_at_seconds=4

play() {
  pause 2
  press -k F11
  pause 6
}

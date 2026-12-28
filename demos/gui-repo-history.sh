# A GUI demo: the window on the stub daemon. `just demo-gui gui-repo-history`.
kind=gui
scenario=full
description="The Repos screen on sample data: recent results on each default branch, and the merge a red one broke on."
poster_at_seconds=6

play() {
  pause 3
  press -k F5
  pause 1
  press -k F5
  pause 8
}

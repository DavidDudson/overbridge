# A GUI demo: the window on the stub daemon. `just demo-gui gui-finished-release`.
kind=gui
scenario=finished
description="The Finished screen on sample data: each row says where its change is on the way to release, and the picked one shows the steps still to run."
poster_at_seconds=3

play() {
  pause 8
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-release-steps`.
kind=gui
scenario=full
description="The Repos screen on sample data: a note on each repo's row that says what holds its next release up."
poster_at_seconds=6

play() {
  pause 3
  press -k F5
  pause 1
  press -k F5
  pause 8
}

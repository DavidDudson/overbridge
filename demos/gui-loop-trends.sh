# A GUI demo: the window on the stub daemon. `just demo-gui gui-loop-trends`.
kind=gui
scenario=full
description="Feedback loops on sample data: loops per merged PR and per finished workspace, stacked by fix stage, and each PR's total."
poster_at_seconds=8

play() {
  pause 3
  press -k F9
  pause 1
  press -k F9
  pause 2
  press v
  press v
  press v
  press v
  pause 6
  press b
  pause 6
  press v
  pause 6
}

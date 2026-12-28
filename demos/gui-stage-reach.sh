# A GUI demo: the window on the stub daemon. `just demo-gui gui-stage-reach`.
kind=gui
scenario=full
description="Perf trends on sample data: the time finished workspaces took to first reach each lifecycle stage, under the check graphs."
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
  pause 10
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-trends-prs`.
kind=gui
scenario=full
description="Perf trends on sample data: check runs, failed runs and reruns per merged PR, mean and median, together and by repo."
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
}

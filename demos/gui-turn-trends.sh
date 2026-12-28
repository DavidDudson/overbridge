# A GUI demo: the window on the stub daemon. `just demo-gui gui-turn-trends`.
kind=gui
scenario=full
description="Perf trends on sample data: turns per merged PR and per finished workspace over time."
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
  press p
  pause 6
}

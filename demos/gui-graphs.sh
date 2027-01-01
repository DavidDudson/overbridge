# A GUI demo: the window on the stub daemon. `just demo-gui gui-graphs`.
kind=gui
scenario=full
description="The overbridge window on sample data: Perf trends and Checks view queue graphs with axis ticks, stacked bars and gaps."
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
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1
  type_text "Tab: @checks"
  pause 1
  press -k Return
  pause 6
}

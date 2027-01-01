# A GUI demo: the window on the stub daemon. `just demo-gui gui-checks-gpu`.
kind=gui
scenario=checks
description="The overbridge window on sample data. Perf's Checks view graphs GPU use beside CPU and memory."
poster_at_seconds=9

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1
  type_text "Tab: @checks"
  pause 1
  press -k Return
  pause 4
  type_text "v"
  pause 4
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-checks-commands`.
kind=gui
scenario=full
description="The overbridge window on sample data. The By command view of Perf's Checks lists each command's run time percentiles, grouped exactly, by close command and by target."
poster_at_seconds=6

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1
  type_text "Tab: @checks"
  pause 1
  press -k Return
  pause 1.5
  type_text "v"
  pause 0.8
  type_text "v"
  pause 0.8
  type_text "v"
  pause 2.5
  type_text "b"
  pause 2
  type_text "b"
  pause 2.5
}

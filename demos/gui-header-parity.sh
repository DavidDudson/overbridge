# A GUI demo: the window on the stub daemon. `just demo-gui gui-header-parity`.
kind=gui
scenario=full
description="The overbridge window on sample data. A configured button with side left sits first in the header row, and the command palette runs Rerun button status."
poster_at_seconds=3

play() {
  pause 4
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1
  type_text "Rerun button"
  pause 2
  press -k Return
  pause 4
}

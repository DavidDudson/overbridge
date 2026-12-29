# A GUI demo: the screensaver over the window. `just demo-gui gui-screensaver`.
kind=gui
scenario=full
description="The overbridge window on sample data. Start screensaver in the command palette covers it with the fleet as craft among planets, and Escape brings the window back."
poster_at_seconds=11

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Start screensaver"
  pause 1.5
  press -k Return
  pause 6
  press -k Escape
  pause 2
}

# A GUI demo: the watch line at the foot of the inbox panel on the stub daemon. `just demo-gui gui-watch-line`.
kind=gui
scenario=full
description="The overbridge window on sample data. Pressing Alt-U opens the Inbox panel, whose last line says the pull request is watched and offers to pause it."
poster_at_seconds=4

play() {
  pause 1
  press -k Shift_L
  pause 1
  press -M alt -k u -m alt
  pause 6
  press -M alt -k u -m alt
  pause 2
}

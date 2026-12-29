# A GUI demo: the inbox as a side of the split, beside the agent and then the turns. `just demo-gui gui-inbox-side`.
kind=gui
scenario=full
description="The overbridge window on sample data. Alt-U puts the Inbox on a side of the split, Alt-N shows the turns beside it, and Alt-U gives the side back."
poster_at_seconds=4

play() {
  pause 1
  press -k Shift_L
  pause 1
  press -M alt -k u -m alt
  pause 4
  press -M alt -k n -m alt
  pause 4
  press -M alt -k u -m alt
  pause 2
}

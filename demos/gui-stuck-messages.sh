# A GUI demo: a stuck agent in the inbox panel on the stub daemon. `just demo-gui gui-stuck-messages`.
kind=gui
scenario=stuck
description="The overbridge window on sample data. Pressing Alt-U opens the Inbox panel: a check result that never reached the agent offers Try again, a numbered reminder says why it was sent, and the last line says the watch stopped after 3 nudges."
poster_at_seconds=4

play() {
  pause 1
  press -k Shift_L
  pause 1
  press -M alt -k u -m alt
  pause 7
}

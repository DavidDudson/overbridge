# A GUI demo: the inbox panel on the stub daemon. `just demo-gui gui-inbox-panel`.
kind=gui
scenario=full
description="The overbridge window on sample data. Pressing Alt-U lists what the agent was sent where the diff was, and pressing it again brings the diff back."
poster_at_seconds=4

play() {
  pause 1
  press -k Shift_L
  pause 1
  press -M alt -k u -m alt
  pause 5
  press -M alt -k u -m alt
  pause 2
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-armada-summary`.
kind=gui
scenario=armada-running
description="The overbridge window on sample data: an armada's summary totals its tickets' steps, PRs, checks, tokens and time, then lists a row for each."
poster_at_seconds=9

play() {
  pause 2
  press -k F11
  pause 3
  press -k s
  pause 6
  press -k s
  pause 3
}

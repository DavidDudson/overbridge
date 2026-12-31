# A GUI demo: what waits on a workspace takes the diff's place, and the diff key gives it back. `just demo-gui gui-pending-takes-diff`.
kind=gui
scenario=demo
description="The overbridge window on sample data. A pending request takes the diff's place beside the agent, and the diff key brings the diff back."
poster_at_seconds=3

play() {
  pause 5
  press -M alt -s 300 -k d -s 100 -m alt
  pause 5
}

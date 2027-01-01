# A GUI demo: approving a waiting plan on its document, on the stub daemon. `just demo-gui gui-plan-approval`.
kind=gui
scenario=plan-approval
description="The overbridge window on sample data. Alt-O shows the waiting plan beside the agent, and y approves it."
poster_at_seconds=4

play() {
  pause 2
  press -s 700 -M alt -k o -m alt
  pause 4
  press -s 700 -k y
  pause 4
}

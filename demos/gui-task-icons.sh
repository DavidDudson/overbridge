# A GUI demo: the task, criteria and inbox icons on the stub daemon. `just demo-gui gui-task-icons`.
kind=gui
scenario=full
description="The overbridge window on sample data. Alt-K lists the agent's tasks and Alt-U its inbox, each drawn with the ship and engineering icons."
poster_at_seconds=4

play() {
  pause 1
  press -k Shift_L
  pause 1
  press -M alt -k k -m alt
  pause 4
  press -M alt -k k -m alt
  pause 1
  press -M alt -k u -m alt
  pause 4
  press -M alt -k u -m alt
  pause 2
}

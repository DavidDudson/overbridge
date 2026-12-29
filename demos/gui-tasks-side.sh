# A GUI demo: the tasks on a side of the split, on the stub daemon. `just demo-gui gui-tasks-side`.
kind=gui
scenario=full
description="The overbridge window on sample data. Pressing Alt-K shows the agent's tasks beside Claude, with what raised a task, and pressing it again gives the side back."
poster_at_seconds=4

play() {
  pause 1
  press -k Shift_L
  pause 1
  press -M alt -k k -m alt
  pause 5
  press -M alt -k k -m alt
  pause 2
}

# A GUI demo: CI, the inbox and the tasks open as sides of the split. `just demo-gui gui-pane-contents`.
kind=gui
scenario=ci-failing
description="The overbridge window on sample data. The CI jobs, the inbox and the tasks each open on a side of the split, beside the agent."
poster_at_seconds=6

play() {
  pause 2
  press -M ctrl -k k -m ctrl
  pause 1
  type_text "CI panel"
  pause 1
  press -k Return
  pause 4
  press -M alt -k u -m alt
  pause 3
  press -M alt -k k -m alt
  pause 3
}

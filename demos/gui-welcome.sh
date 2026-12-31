# A GUI demo: the welcome, opened from the command palette and skipped. `just demo-gui gui-welcome`.
kind=gui
scenario=full
description="The overbridge window on sample data: the command palette opens the welcome, which explains workspaces, the PR watch, the check queue and armadas."
poster_at_seconds=7

play() {
  pause 1
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "@welcome"
  pause 1.5
  press -k Return
  pause 5
  press -k Return
  pause 2
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-palette`.
kind=gui
scenario=full
description="The overbridge window on sample data. Ctrl+K opens the command palette, and running Scenario: many raises the count to eighty workspaces."
poster_at_seconds=5

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Scenario: many"
  pause 1.5
  press -k Return
  pause 3
}

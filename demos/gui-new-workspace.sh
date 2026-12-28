# A GUI demo: the window on the stub daemon. `just demo-gui gui-new-workspace`.
kind=gui
scenario=full
description="The overbridge window on sample data. An agent pane with no session offers Start agent, and New workspace in the command palette asks for a repository and a name."
poster_at_seconds=7

play() {
  pause 3
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "New workspace"
  pause 1.5
  press -k Return
  pause 2
  type_text "webshop"
  pause 1
  press -k Tab
  pause 0.5
  type_text "checkout-button"
  pause 3
}

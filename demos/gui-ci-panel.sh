# A GUI demo: the window on the stub daemon. `just demo-gui gui-ci-panel`.
kind=gui
scenario=headers
description="The overbridge window on sample data. Show CI panel opens a workspace PR's jobs as a graph beside the agent, grouped under workflows that collapse."
poster_at_seconds=13

play() {
  pause 2
  press -M ctrl -k k -m ctrl
  pause 1
  type_text "failing"
  pause 1
  press -k Return
  pause 2
  press -M ctrl -k k -m ctrl
  pause 1
  type_text "CI panel"
  pause 1
  press -k Return
  pause 8
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-start-item`.
kind=gui
scenario=full
description="The overbridge window on sample data. Start work item in the command palette takes an item id alone, with an optional repository and first prompt."
poster_at_seconds=8

play() {
  pause 3
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Start work item"
  pause 1.5
  press -k Return
  pause 2
  type_text "123"
  pause 1
  press -k Tab
  pause 0.5
  press -k Tab
  pause 0.5
  type_text "Fix the flaky login test"
  pause 3
  press -k Return
  pause 3
}

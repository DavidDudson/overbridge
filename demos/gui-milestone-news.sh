# A GUI demo: the window on the stub daemon. `just demo-gui gui-milestone-news`.
kind=gui
scenario=empty
description="The overbridge window on sample data. New milestones widen the title bar icon, which says what happened and to which PR, one after another, then narrows again."
poster_at_seconds=6

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Scenario: full"
  pause 1.5
  press -k Return
  pause 19
}

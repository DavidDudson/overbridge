# A GUI demo: opening the Plan pane from the command palette and approving the plan there, on the stub daemon. `just demo-gui gui-plan-pane`.
kind=gui
scenario=plan-approval
description="The overbridge window on sample data. The palette opens the Plan pane beside the agent, and y approves the waiting plan."
poster_at_seconds=9

play() {
  pause 2
  press -s 700 -M ctrl -k k -m ctrl
  pause 1
  type_text "Show plan"
  pause 1
  press -s 700 -k Return
  pause 4
  press -s 700 -k y
  pause 4
}

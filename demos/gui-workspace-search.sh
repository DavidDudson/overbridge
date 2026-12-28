# A GUI demo: searching the workspace list. `just demo-gui gui-workspace-search`.
kind=gui
scenario=full
description="The overbridge window on sample data. The slash key focuses the search field, typing opens the folded groups and marks what matched, the arrows move through the matches and Escape restores the folds."
poster_at_seconds=6

play() {
  pause 2
  press -s 500 -k slash -s 300
  pause 1
  type_text "ws"
  pause 2.5
  press -k Down
  pause 1.5
  press -k Up
  pause 1.5
  press -k Escape
  pause 2.5
}

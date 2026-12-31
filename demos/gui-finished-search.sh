# A GUI demo: searching the Finished list. `just demo-gui gui-finished-search`.
kind=gui
scenario=finished
description="The Finished screen on sample data. The slash key focuses the find field, typing filters the list and marks what matched, the arrows move through the matches and Escape clears it."
poster_at_seconds=6

play() {
  pause 3
  press -s 500 -k slash -s 300
  pause 1
  type_text "cache"
  pause 3
  press -k Down
  pause 2
  press -k Escape
  pause 2.5
}

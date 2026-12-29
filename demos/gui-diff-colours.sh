# A GUI demo: the diff's colours. `just demo-gui gui-diff-colours`.
kind=gui
scenario=full
description="The full diff on sample data. Removed text is red and added text green with no background, and the word diff bolds the changed words."
poster_at_seconds=8

play() {
  pause 2
  press -s 300 -M alt -M shift -s 300 -k d -s 100 -m shift -m alt
  pause 2.5
  type_text "m"
  pause 2.5
  type_text "m"
  pause 3
}

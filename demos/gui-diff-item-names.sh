# A GUI demo: item names in the diff. `just demo-gui gui-diff-item-names`.
kind=gui
scenario=full
description="The full diff on sample data. Item names, off at first, are turned on and off again."
poster_at_seconds=6

play() {
  pause 2
  press -s 300 -M alt -M shift -s 300 -k d -s 100 -m shift -m alt
  pause 2.5
  type_text "p"
  pause 3
  type_text "p"
  pause 2
}

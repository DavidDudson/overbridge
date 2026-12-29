# A GUI demo: the diff header naming the compared scope. `just demo-gui gui-diff-menu`.
kind=gui
scenario=full
description="The full diff on sample data. The header names what is compared only when it is not the branch."
poster_at_seconds=4

play() {
  pause 2
  press -s 300 -M alt -M shift -s 300 -k d -s 100 -m shift -m alt
  pause 2.5
  type_text "t"
  pause 2.5
  type_text "t"
  pause 2.5
  type_text "t"
  pause 2
}

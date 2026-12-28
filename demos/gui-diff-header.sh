# A GUI demo: the diff header. `just demo-gui gui-diff-header`.
kind=gui
scenario=full
description="The full diff on sample data. Its header holds the scope and the focused or everything view, and follows each change."
poster_at_seconds=4

play() {
  pause 2
  press -s 300 -M alt -M shift -s 300 -k d -s 100 -m shift -m alt
  pause 2.5
  type_text "a"
  pause 2.5
  type_text "a"
  pause 2
}

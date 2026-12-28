# A GUI demo: first and last row keys. `just demo-gui gui-list-keys`.
kind=gui
scenario=full
description="The overbridge window on sample data. On the Work and Reviews screens, Shift-G jumps the selection to the last row and g back to the first."
poster_at_seconds=4

play() {
  pause 2
  press -s 500 -k F3 -s 300
  pause 2
  press -M shift -s 300 -k g -s 100 -m shift
  pause 2.5
  type_text "g"
  pause 2.5
  press -s 300 -k F4 -s 300
  pause 2
  press -M shift -s 300 -k g -s 100 -m shift
  pause 2.5
  type_text "g"
  pause 2.5
}

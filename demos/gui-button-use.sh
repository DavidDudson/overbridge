# A GUI demo: the window on the stub daemon. `just demo-gui gui-button-use`.
kind=gui
scenario=full
description="Button use on sample data: every control with its clicks, screen and last use, never-clicked ones first."
poster_at_seconds=8

play() {
  pause 3
  press -k F9
  pause 1
  press -k F9
  pause 2
  for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13; do
    press v
  done
  pause 6
  press /
  type_text "split"
  pause 5
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-repos`.
kind=gui
scenario=full
description="The Repos screen on sample data: every registered repo with its default branch CI, then one repo page opened from the Running screen."
poster_at_seconds=7

play() {
  pause 3
  press -k F5
  pause 1
  press -k F5
  pause 5
  press -k F6
  pause 2
  type_text "6"
  pause 1
  type_text "j"
  pause 1
  type_text "g"
  pause 4
}

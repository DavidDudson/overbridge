# A GUI demo: the window on the stub daemon. `just demo-gui gui-main-checkout`.
kind=gui
scenario=full
description="A repo page on sample data: its read-only checkout of main, why the last sync left it alone, and the apps run from it."
poster_at_seconds=14

play() {
  pause 3
  press -k F5
  pause 1
  press -k F5
  pause 2
  press -k F6
  pause 2
  type_text "6"
  pause 1
  type_text "j"
  pause 1
  type_text "g"
  pause 7
}

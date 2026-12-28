# A GUI demo: the window on the stub daemon. `just demo-gui gui-refused-checks`.
kind=gui
scenario=groups
description="The overbridge window on sample data. The hover card of a workspace waiting on checks lists a check refused as too broad on its Checks step."
poster_at_seconds=8

play() {
  pause 3
  press -s 500 -k slash -s 300
  pause 1
  type_text "waiting-on-checks"
  pause 2
  press -s 500 -k Return -s 300
  pause 8
}

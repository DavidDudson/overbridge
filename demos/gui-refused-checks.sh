# A GUI demo: the window on the stub daemon. `just demo-gui gui-refused-checks`.
kind=gui
scenario=groups
description="The overbridge window on sample data. The hover card of a sample workspace lists a check refused as too broad on its Checks step."
poster_at_seconds=8

play() {
  pause 3
  press -s 300 -k j -s 300
  pause 9
}

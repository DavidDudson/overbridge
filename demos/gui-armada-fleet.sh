# A GUI demo: five armadas at one planet in the screensaver. `just demo-gui gui-armada-fleet`.
kind=gui
scenario=armada-fleet
description="Five armadas implementing at once, on sample data. Each flies its own ship race, and their mother ships wait beside the planet on the black hole's side without overlapping."
poster_at_seconds=12

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Start screensaver"
  pause 1.5
  press -k Return
  pause 10
  press -k Escape
  pause 2
}

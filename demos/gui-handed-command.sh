# A GUI demo: a command handed to you, and one already running. `just demo-gui gui-handed-command`.
kind=gui
scenario=handed
description="The overbridge window on sample data. Claude hands over a sign-in command to run or deny, and a running one offers its sign-in page and Stop."
poster_at_seconds=4

play() {
  pause 2
  press -M alt -s 300 -k r -s 100 -m alt
  pause 5
  press -s 300 -k j -s 300
  pause 5
}

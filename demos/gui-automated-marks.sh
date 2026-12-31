# A GUI demo: the window on the stub daemon. `just demo-gui gui-automated-marks`.
kind=gui
scenario=full
description="The overbridge window on sample data: the tasks panel marks the task an automated message opened with an inbox icon, and the inbox panel lists unread, delivered and acknowledged messages apart."
poster_at_seconds=6

play() {
  pause 2
  press -s 300 -M alt -s 300 -k k -s 100 -m alt
  pause 5
  press -s 300 -M alt -s 300 -k u -s 100 -m alt
  pause 6
}

# shellcheck shell=bash disable=SC2034
# A GUI demo: the sidebar leaves every screen but Fleet and Reviews. `just demo-gui gui-hidden-sidebar`.
kind=gui
scenario=full
description="The overbridge window on sample data: Work and Checks take the whole width with no sidebar, Reviews keeps its list and Fleet comes back as it was."
poster_at_seconds=4

play() {
  pause 2
  press -s 500 -k F4 -s 300
  pause 3
  press -s 500 -k F7 -s 300
  pause 3
  press -s 500 -k F3 -s 300
  pause 3
  press -s 500 -k F2 -s 300
  pause 3
}

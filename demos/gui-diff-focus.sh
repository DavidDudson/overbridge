# shellcheck shell=bash disable=SC2034
# A GUI demo: held findings move the review diff. `just demo-gui gui-diff-focus`.
kind=gui
scenario=full
description="The overbridge window on sample data: on the Reviews screen, moving through the held findings selects each one's line in the diff."
poster_at_seconds=8

play() {
  pause 2
  press -s 500 -k F3
  pause 3
  press -s 500 f
  pause 3
  press -s 500 j
  pause 3
  press -s 500 k
  pause 3
}

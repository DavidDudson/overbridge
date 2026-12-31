# shellcheck shell=bash disable=SC2034
# A GUI demo: held findings as cards in the review diff. `just demo-gui gui-review-cards`.
kind=gui
scenario=held-review
description="The overbridge window on sample data: on the Reviews screen, held findings sit as cards in the diff, and one is dropped and kept again."
poster_at_seconds=13

play() {
  pause 2
  press -s 500 -k F3
  pause 4
  press -s 500 f
  pause 3
  press -s 500 j
  pause 3
  press -s 500 -k space
  pause 3
  press -s 500 -k space
  pause 3
}

# shellcheck shell=bash disable=SC2034
# A GUI demo: the Reviews sidebar. `just demo-gui gui-review-sidebar`.
kind=gui
scenario=full
description="The overbridge window on sample data: the Reviews sidebar lists pull requests as cards in sections that fold, your own are on the PRs screen."
poster_at_seconds=3

play() {
  pause 2
  press -s 500 -k F3 -s 300
  pause 3
  type_text "j"
  pause 2.5
  type_text " "
  pause 2.5
  type_text " "
  pause 2.5
  press -s 500 -k F12 -s 300
  pause 3
}

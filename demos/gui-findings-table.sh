# shellcheck shell=bash disable=SC2034
# A GUI demo: the held findings as a table that moves the diff. `just demo-gui gui-findings-table`.
kind=gui
scenario=held-review
description="The overbridge window on sample data: held findings beside the diff as a table, each picked row scrolling to its lines."
poster_at_seconds=9

play() {
  pause 2
  press -s 500 -k F3
  pause 3
  press -M alt -k 2 -m alt
  pause 3
  press -M ctrl -k k -m ctrl
  pause 2
  type_text "findings panel"
  pause 2
  press -s 500 -k Return
  pause 3
  press -s 500 j
  pause 3
  press -s 500 j
  pause 3
  press -s 500 k
  pause 3
  press -s 500 -k space
  pause 3
}

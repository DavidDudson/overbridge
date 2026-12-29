# shellcheck shell=bash disable=SC2034
# A GUI demo: PR actions from a row. `just demo-gui gui-pr-actions`.
kind=gui
scenario=prs
description="The overbridge window on sample data: a ready pull request's row offers merge and auto-merge, and the first press of m asks for a second."
poster_at_seconds=10

play() {
  pause 2
  press -s 500 -k F3 -s 300
  press -s 500 -k F3 -s 300
  press -s 500 -k Tab -s 300
  pause 3
  type_text "j"
  pause 1
  type_text "j"
  pause 3
  type_text "m"
  pause 4
}

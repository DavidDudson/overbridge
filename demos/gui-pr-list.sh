# shellcheck shell=bash disable=SC2034
# A GUI demo: your PRs in the window. `just demo-gui gui-pr-list`.
kind=gui
scenario=prs
description="The overbridge window on sample data: your pull requests, with silenced rows marked and a stack that space unfolds and folds."
poster_at_seconds=8

play() {
  pause 2
  press -s 500 -k F3 -s 300
  press -s 500 -k F3 -s 300
  press -s 500 -k Tab -s 300
  pause 3
  type_text "j"
  pause 1
  type_text "j"
  pause 1
  type_text "j"
  pause 1.5
  type_text " "
  pause 4
  type_text " "
  pause 2.5
}

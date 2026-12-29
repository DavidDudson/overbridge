# shellcheck shell=bash disable=SC2034
# A GUI demo: decorator columns and badges on your PRs. `just demo-gui gui-pr-decorators`.
kind=gui
scenario=prs
description="The overbridge window on sample data: your pull requests with a size column and a badge from the configured decorators."
poster_at_seconds=8

play() {
  pause 2
  press -s 500 -k F3 -s 300
  press -s 500 -k F3 -s 300
  press -s 500 -k Tab -s 300
  pause 4
  type_text "j"
  pause 1
  type_text "j"
  pause 1
  type_text "j"
  pause 4
}

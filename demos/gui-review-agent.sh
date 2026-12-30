# shellcheck shell=bash disable=SC2034
# A GUI demo: the Claude panel beside a review. `just demo-gui gui-review-agent`.
kind=gui
scenario=demo
description="The overbridge window on sample data: the Reviews screen shows the review workspace's Claude session beside the pull request's diff."
poster_at_seconds=4

play() {
  pause 2
  press -s 500 -k F3 -s 300
  pause 6
}

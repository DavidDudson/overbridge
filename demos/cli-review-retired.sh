# shellcheck shell=bash disable=SC2034
# A terminal demo: a typed review command is refused under the next major. `just demo-tui cli-review-retired`.
kind=tui
description="In a terminal under the next major release, overbridge review post and approve are refused and point to the Reviews screen."
poster_at_seconds=15

play() {
  pause 2
  run " export OVERBRIDGE_NEXT=1 OVERBRIDGE_NO_SERVER=1; cd $DEMO_WORK/src/api; clear"
  pause 1
  run "overbridge review post"
  pause 5
  run "overbridge review approve"
  pause 6
}

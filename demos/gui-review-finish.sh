# shellcheck shell=bash disable=SC2034
# A GUI demo: finishing a review from the bar under the diff. `just demo-gui gui-review-finish`.
kind=gui
scenario=held-review
description="The overbridge window on sample data: a bar under the review diff shows what will be sent, and Request changes asks before it sends."
poster_at_seconds=11
export OB_GUI_FRAMES=1

play() {
  pause 2
  press -s 500 -k F3
  pause 4
  printf 'move 617 622\nclick\n' >"$DEMO_WORK/click.steps"
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/click.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
  pause 5
  press -s 500 -k Escape
  pause 3
}

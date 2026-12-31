# shellcheck shell=bash disable=SC2034
# A GUI demo: the header over a held review's diff folds. `just demo-gui gui-review-header`.
kind=gui
scenario=held-review
description="The overbridge window on sample data: a header over the review diff holds the questions, checks and summary, and folds away."
poster_at_seconds=5
export OB_GUI_FRAMES=1

play() {
  pause 2
  press -s 500 -k F3
  pause 4
  printf 'move 450 54\nclick\n' >"$DEMO_WORK/click.steps"
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/click.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
  pause 5
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/click.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
  pause 3
}

# A GUI demo: review feedback beside the diff it is about. `just demo-gui gui-feedback`.
kind=gui
scenario=full
description="The overbridge window on sample data. The feedback icon opens every review comment from the panel, bots and people, with its category and recommended outcome, and a click on a fixed one shows the diff from the commit it was found in to the commit that fixed it."
poster_at_seconds=9
export OB_GUI_FRAMES=1

play() {
  pause 2
  printf 'move 1020 64\nclick\nwait 3000\nmove 560 271\nclick\nwait 4000\nmove 560 343\nclick\n' >"$DEMO_WORK/click.steps"
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/click.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
  pause 4
}

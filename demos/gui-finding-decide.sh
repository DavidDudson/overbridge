# A GUI demo: deciding a review finding from the Feedback panel. `just demo-gui gui-finding-decide`.
kind=gui
scenario=full
description="The overbridge window on sample data. The Feedback panel says who decided each review finding and how, and dismisses one that was left for the user."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  pause 2
  printf 'move 1031 64\nclick\nwait 3000\nmove 565 463\nclick\nwait 3000\nmove 545 540\nclick\n' >"$DEMO_WORK/click.steps"
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/click.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
  pause 4
}

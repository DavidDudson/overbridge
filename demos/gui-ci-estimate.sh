# A GUI demo: when a running CI will finish. `just demo-gui gui-ci-estimate`.
kind=gui
scenario=full
description="The overbridge window on sample data. A click on the CI mark of a pull request opens its job graph, headed by about how long CI has left."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  pause 2
  printf 'move 895 64\nclick\nmove 895 120\n' >"$DEMO_WORK/click.steps"
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/click.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
  pause 8
}

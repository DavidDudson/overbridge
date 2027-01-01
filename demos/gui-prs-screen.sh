# shellcheck shell=bash disable=SC2034
# A GUI demo: the PRs screen. `just demo-gui gui-prs-screen`.
kind=gui
scenario=full
description="The overbridge window on sample data: the PRs screen lists your pull requests with their CI marks, and pointing at a mark shows the job graph."
poster_at_seconds=7
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-prs-screen.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

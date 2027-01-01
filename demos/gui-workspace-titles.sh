# shellcheck shell=bash disable=SC2034
# A GUI demo: workspaces named by their ticket title on Audit. `just demo-gui gui-workspace-titles`.
kind=gui
scenario=full
description="The overbridge window on sample data: Audit names each workspace by its ticket or pull request title."
poster_at_seconds=8

play() {
  pause 2
  press -s 500 -k F10
  pause 14
}

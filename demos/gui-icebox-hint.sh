# shellcheck shell=bash disable=SC2034
# A GUI demo: the icebox hint on a workspace card. `just demo-gui gui-icebox-hint`.
kind=gui
scenario=groups
description="The overbridge window on sample data: a workspace card says its draft pull requests have been idle 21 days and asks whether to icebox it."
poster_at_seconds=4

play() {
  pause 10
}

# shellcheck shell=bash disable=SC2034
# A GUI demo: the Work screen's Kanban view. `just demo-gui gui-kanban`.
kind=gui
scenario=work
description="The overbridge window on sample data: the Work screen switches to a Kanban view with a column per ticket status, and the keys move between columns."
poster_at_seconds=8

play() {
  pause 2
  type_text "v"
  pause 1.5
  type_text "v"
  pause 4
  type_text "h"
  pause 1.5
  type_text "l"
  pause 2.5
}

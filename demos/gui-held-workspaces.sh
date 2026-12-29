# shellcheck shell=bash disable=SC2034
# A GUI demo: the Work screen's Held view. `just demo-gui gui-held-workspaces`.
kind=gui
scenario=groups
description="The overbridge window on sample data: the Work screen's Held view lists the frozen and iceboxed workspaces, and z or the Thaw button thaws one."
poster_at_seconds=8

play() {
  pause 2
  press -s 500 -k F4
  pause 2
  press -s 500 -k v -s 800
  press -s 500 -k v
  pause 6
  press -s 500 -k z
  pause 4
}

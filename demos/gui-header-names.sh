# A GUI demo: running checks by name in the header. `just demo-gui gui-header-names`.
kind=gui
scenario=full
description="The overbridge window on sample data. The workspace header names each running check and CI job, counts the queued ones and says when they should all be done."
poster_at_seconds=3

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1
  type_text "Running checks"
  pause 1
  press -k Return
  pause 5
}

# A GUI demo: the window on the stub daemon. `just demo-gui gui-header-checks`.
kind=gui
scenario=full
description="The overbridge window on sample data. The workspace header shows an icon for each running and queued check, and the panel lists wait times, estimates and the latest runs."
poster_at_seconds=8

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1
  type_text "Running checks"
  pause 1
  press -k Return
  pause 5
}

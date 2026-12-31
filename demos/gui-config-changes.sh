# A GUI demo: a config.yml change in the Requests pane. `just demo-gui gui-config-changes`.
kind=gui
scenario=full
description="The overbridge window on sample data. The Requests pane shows a proposed config.yml change with its diff and reason, and asks to confirm before it applies or rejects it."
poster_at_seconds=8

play() {
  pause 2
  press -M alt -s 300 -k 2 -s 100 -m alt
  pause 2
  press -M alt -s 300 -k r -s 100 -m alt
  pause 5
  press -s 300 -k a -s 300
  pause 3
  press -s 300 -k Escape -s 300
  pause 1
  press -s 300 -k d -s 300
  pause 3
  press -s 300 -k Escape -s 300
  pause 2
}

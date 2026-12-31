# A GUI demo: each side of the split is headed by its pane's icon. `just demo-gui gui-pane-icons`.
kind=gui
scenario=full
description="The overbridge window on sample data. Each side of the split is headed by an icon, and Alt-U swaps the diff's icon for the Inbox's and back."
poster_at_seconds=2

play() {
  pause 1
  press -k Shift_L
  pause 3
  press -M alt -k u -m alt
  pause 3
  press -M alt -k u -m alt
  pause 3
}

# A GUI demo: the Changelog screen on the stub daemon. `just demo-gui changelog`.
kind=gui
scenario=full
description="The overbridge window on sample data. The command palette opens the Changelog screen, which switches between the new entries and the release notes."
poster_at_seconds=6

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1
  type_text "Tab: @changelog"
  pause 1
  press -k Return
  pause 4
  press -k Right
  pause 4
  press -k Left
  pause 2
}

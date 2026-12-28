# A GUI demo: fuzzy matching in the command palette and the workspace search. `just demo-gui gui-fuzzy-search`.
kind=gui
scenario=full
description="The overbridge window on sample data. Ctrl+K opens the command palette, where a few letters from a scenario's name find it, the closest match first and the matched letters marked. The workspace search then marks letters the same way."
poster_at_seconds=7

play() {
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "scmny"
  pause 3
  press -k Escape
  pause 1
  press -s 500 -k slash -s 300
  pause 1
  type_text "ws"
  pause 3
  press -k Escape
  pause 2
}

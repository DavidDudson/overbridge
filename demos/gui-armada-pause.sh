# A GUI demo: the window on the stub daemon. `just demo-gui gui-armada-pause`.
kind=gui
scenario=armada-running
description="The overbridge window on sample data: pausing an armada from the command palette marks its head in the sidebar paused, and resuming it clears the mark."
poster_at_seconds=8

play() {
  # a pause needs the person's token, which a real server writes
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge"
  echo demo >"$OVERBRIDGE_ROOT/.overbridge/action-human-token"
  pause 2
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Pause armada"
  pause 1.5
  press -k Return
  pause 4
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "Resume armada"
  pause 1.5
  press -k Return
  pause 3
}

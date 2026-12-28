# A GUI demo: the window on the stub daemon. `just demo-gui gui-key-bindings`.
kind=gui
scenario=full
description="The overbridge window on sample data. Alt+J, a chord from the config, opens and closes the proposals, and the shortcuts sheet lists the chords the config adds."
poster_at_seconds=7

play() {
  pause 2
  press -s 300 -M alt -s 300 -k j -s 100 -m alt
  pause 2
  press -s 300 -M alt -s 300 -k j -s 100 -m alt
  pause 2
  type_text "?"
  pause 4
}

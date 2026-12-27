# A GUI demo: the diff header's layout buttons on the stub daemon. `just demo-gui diff-layout`.
kind=gui
scenario=full
description="The overbridge window on sample data. The full diff opens side by side, then steps through word diff and unified while the header buttons follow."
poster_at_seconds=4

play() {
  pause 2
  press -s 300 -M alt -M shift -s 300 -k d -s 100 -m shift -m alt
  pause 3
  press m
  pause 3
  press m
  pause 3
  press m
  pause 2
}

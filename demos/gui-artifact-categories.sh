# A GUI demo: artifacts grouped by category, on the stub daemon. `just demo-gui gui-artifact-categories`.
kind=gui
scenario=full
description="The artifacts side on sample data: it opens on the evidence, ahead of the newer plan and check output."
poster_at_seconds=7

play() {
  pause 3
  press -M alt -k o -m alt
  pause 5
  press -M alt -k o -m alt
  pause 1.5
}

# A GUI demo: which unchanged signatures the diff draws. `just demo-gui gui-diff-signatures`.
kind=gui
scenario=signatures
description="A one-line change in the full diff. Only the changed method and its impl are named, until the header's menu shows every signature or none."
poster_at_seconds=4
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-diff-signatures.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

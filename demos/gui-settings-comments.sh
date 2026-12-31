# A GUI demo: the Commenting page of Settings, on the stub daemon. `just demo-gui gui-settings-comments`.
kind=gui
scenario=demo
description="The overbridge window on sample data: the Commenting page of Settings switches to Pre-merge proposal, then turns comments off for one repo."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-comments.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

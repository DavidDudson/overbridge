# A GUI demo: the Settings screen, on the stub daemon. `just demo-gui gui-settings`.
kind=gui
scenario=demo
description="The overbridge window on sample data: Settings opens on the Check queue page, a heavy limit above the total shows an error, and a corrected value is saved."
poster_at_seconds=13
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

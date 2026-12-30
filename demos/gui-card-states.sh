# A GUI demo: the Card states settings page, on the stub daemon. `just demo-gui gui-card-states`.
kind=gui
scenario=demo
description="The overbridge window on sample data: Settings opens on the Card states page, a state gets a new label and colour, and the change is saved."
poster_at_seconds=11
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-card-states.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

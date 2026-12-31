# A GUI demo: the Agents page of Settings, on the stub daemon. `just demo-gui gui-settings-agents`.
kind=gui
scenario=demo
description="The overbridge window on sample data: Settings opens the Agents page, a model is picked for one kind of agent and saved, then the page is shown for one repo."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-agents.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

# A GUI demo: per-repo overrides in Settings, on the stub daemon. `just demo-gui gui-settings-repo-overrides`.
kind=gui
scenario=demo
description="The overbridge window on sample data: Settings switches to one repo, a value is overridden for it and saved, then the repo is reset to the global values."
poster_at_seconds=11
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-repo-overrides.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}
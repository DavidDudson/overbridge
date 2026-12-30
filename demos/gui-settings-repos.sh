# A GUI demo: the Settings Repos page, on the stub daemon. `just demo-gui gui-settings-repos`.
kind=gui
scenario=demo
description="The overbridge window on sample data: the Repos page points out a repo registered twice, asks before dropping one a workspace uses, and drops it on save."
poster_at_seconds=8
export OB_GUI_FRAMES=1

play() {
  "$root/target/debug/ob-gui-drive" "$root/demos/gui-settings-repos.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

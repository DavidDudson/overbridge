# A GUI demo: the welcome, opened from the command palette, through its features, risk profile, review and automation pages. `just demo-gui gui-welcome`.
kind=gui
scenario=full
description="The overbridge window on sample data: the command palette opens the welcome, which explains workspaces, the PR watch, the check queue and armadas, offers a risk profile and the review and approval settings, then shows what merges without you."
poster_at_seconds=10

play() {
  pause 1
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "@welcome"
  pause 1.5
  press -k Return
  pause 3
  press -k Return
  pause 6
  press -k Return
  pause 5
  press -k Return
  pause 6
  press -k Return
  pause 2
}

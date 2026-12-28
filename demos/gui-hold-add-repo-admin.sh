# A GUI demo: the window on the stub daemon. `just demo-gui gui-hold-add-repo-admin`.
kind=gui
scenario=full
description="The overbridge window on sample data. The command palette holds a workspace, adds a repository to it and starts an admin workspace."
poster_at_seconds=6

command_of() {
  press -s 300 -M ctrl -s 300 -k k -s 100 -m ctrl
  pause 1.5
  type_text "$1"
  pause 1.5
  press -k Return
  pause 2
}

play() {
  pause 3
  command_of "Hold until"
  type_text "acme/api#41"
  pause 2
  press -k Escape
  pause 1
  command_of "Add a repo"
  type_text "web"
  pause 2
  press -k Escape
  pause 1
  command_of "New admin"
  type_text "ops"
  pause 3
}

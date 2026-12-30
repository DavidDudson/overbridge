# A terminal demo: real commands against throwaway repos. `just demo-tui cli-auto-merge`.
kind=tui
description="In a terminal, the root config.yml turns agent.auto-merge on for one repo, overbridge config check accepts it and refuses a value that is not true or false."
poster_at_seconds=12

play() {
  printf 'repos:\n  webshop:\n    agent:\n      auto-merge: true\n' >"$OVERBRIDGE_ROOT/config.yml"
  pause 2
  run " clear; cat ws/config.yml"
  pause 3
  run "overbridge config check"
  pause 4
  run "sed -i s/true/sometimes/ ws/config.yml"
  pause 2
  run "overbridge config check"
  pause 5
}

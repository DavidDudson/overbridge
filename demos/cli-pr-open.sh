# A terminal demo: real commands against throwaway repos. `just demo-tui cli-pr-open`.
kind=tui
description="In a terminal, the root config.yml sets agent.pr-open to ready-on-green, overbridge config check accepts it and refuses an unknown value."
poster_at_seconds=12

play() {
  printf 'defaults:\n  agent:\n    pr-open: ready-on-green\n' >"$OVERBRIDGE_ROOT/config.yml"
  pause 2
  run " clear; cat ws/config.yml"
  pause 3
  run "overbridge config check"
  pause 4
  run "sed -i s/ready-on-green/later/ ws/config.yml"
  pause 2
  run "overbridge config check"
  pause 5
}

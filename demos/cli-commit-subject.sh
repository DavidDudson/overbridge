# A terminal demo: real commands against throwaway repos. `just demo-tui cli-commit-subject`.
kind=tui
description="In a terminal, the root config.yml sets a commit subject template and turns attribution lines off for one repo, overbridge config check accepts it and refuses an unknown placeholder."
poster_at_seconds=12

play() {
  printf 'repos:\n  webshop:\n    agent:\n      commit-subject: "{id}: {summary}"\n      attribution: false\n' >"$OVERBRIDGE_ROOT/config.yml"
  pause 2
  run " clear; cat ws/config.yml"
  pause 4
  run "overbridge config check"
  pause 4
  run "sed -i 's/{id}/{ticket}/' ws/config.yml"
  pause 2
  run "overbridge config check"
  pause 5
}

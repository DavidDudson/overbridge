# A terminal demo: real commands against throwaway repos. `just demo-tui cli-warm`.
kind=tui
description="In a terminal, overbridge check --warm builds a new default-branch commit once, writes its log and records the commit."
poster_at_seconds=20

play() {
  # the warm block is setup, not the story
  printf 'warm:\n  repos:\n    webshop:\n      - echo built cart, checkout and search\n' >"$OVERBRIDGE_ROOT/config.yml"
  pause 2
  run " clear; cat ws/config.yml"
  pause 3
  run "overbridge check --warm"
  pause 4
  run "cat ws/.overbridge/warm/webshop.log"
  pause 3
  run "cat ws/.overbridge/warm/webshop.sha"
  pause 3
  run "overbridge check --warm && echo already warm"
  pause 4
}

# A terminal demo: real commands against a throwaway overbridge.yml. `just demo-tui cli-pr-scope`.
kind=tui
description="In a terminal, overbridge config check refuses an unknown pr-scope, then accepts owner, which finds an item's open PRs in your other repos."
poster_at_seconds=24

play() {
  pause 3
  run " cd src/webshop; clear"
  run " printf 'version: 1\\nproject-management:\\n  name: github\\n  project: acme/webshop\\n  pr-scope: org\\n' > overbridge.yml; clear"
  pause 2
  run "cat overbridge.yml"
  pause 3
  run "overbridge config check overbridge.yml"
  pause 4
  run "sed -i 's/pr-scope: org/pr-scope: owner/' overbridge.yml"
  pause 2
  run "overbridge config check overbridge.yml"
  pause 6
}

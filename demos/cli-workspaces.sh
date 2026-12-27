# A terminal demo: real commands against throwaway repos. `just demo-tui cli-workspaces`.
kind=tui
description="In a terminal, overbridge new creates a workspace holding two repositories, and overbridge status lists each workspace with its worktrees."
poster_at_seconds=13

play() {
  pause 1
  run "overbridge new checkout-button -r webshop -r api"
  pause 2
  run "overbridge new dark-mode -r webshop"
  pause 2
  run "overbridge status --all"
  pause 3
}

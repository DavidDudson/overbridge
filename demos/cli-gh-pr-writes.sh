# A terminal demo: PR writes through overbridge against a stub gh. `just demo-tui cli-gh-pr-writes`.
kind=tui
description="In a terminal, overbridge gh pr opens and merges a pull request through gh, and the tool list shows the four gh_pr tools."
poster_at_seconds=16

play() {
  printf '#!/bin/sh\ncase "$1 $2" in\n  "pr create") echo https://github.com/acme/shop/pull/7;;\n  "pr merge") echo "Squashed and merged pull request acme/shop#7";;\nesac\n' >"$DEMO_WORK/bin/gh"
  chmod +x "$DEMO_WORK/bin/gh"
  pause 2
  run " clear; overbridge gh pr create --title 'Fix the cart total' --body 'Rounds once.'"
  pause 4
  run "overbridge gh pr merge 7 --squash"
  pause 4
  run "overbridge native-tools ls | grep gh_pr"
  pause 8
}

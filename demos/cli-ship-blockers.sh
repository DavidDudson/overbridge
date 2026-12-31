# A terminal demo: a merge is refused while the PR is blocked. `just demo-tui cli-ship-blockers`.
kind=tui
description="In a terminal, overbridge gh pr merge is refused because a review thread is open, the base conflicts and a check failed."
poster_at_seconds=24

play() {
  local api=$OVERBRIDGE_ROOT/shop/api head
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge" "$OVERBRIDGE_ROOT/shop"
  printf '{"version":1,"workspaces":{"shop":{"repos":{"api":{"branch":"price-fix"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  git clone -q "$DEMO_WORK/src/api" "$api"
  git -C "$api" checkout -qb price-fix
  echo 'round up' >"$api/price"
  git -C "$api" add price
  git -C "$api" commit -qm 'round up'
  echo 'round down' >"$DEMO_WORK/src/api/price"
  git -C "$DEMO_WORK/src/api" add price
  git -C "$DEMO_WORK/src/api" commit -qm 'round down'
  git -C "$api" remote set-url origin git@github.com:acme/api.git
  head=$(git -C "$api" rev-parse HEAD)
  printf '#!/bin/sh\nexec git-upload-pack "%s"\n' "$DEMO_WORK/src/api" >"$DEMO_WORK/bin/ssh"
  cat >"$DEMO_WORK/bin/gh" <<EOF
#!/bin/sh
case "\$1 \$2" in
  "repo view") echo '{"nameWithOwner":"acme/api"}';;
  "pr view") echo '{"number":7,"state":"OPEN","headRefName":"price-fix","headRefOid":"$head","baseRefName":"main","mergeable":"UNKNOWN","reviewDecision":"","statusCheckRollup":[{"name":"test","status":"COMPLETED","conclusion":"FAILURE"}]}';;
  "api graphql") echo '{"data":{"repository":{"pullRequest":{"reviewThreads":{"pageInfo":{"hasNextPage":false},"nodes":[{"isResolved":false}]}}}}}';;
esac
EOF
  chmod +x "$DEMO_WORK/bin/gh" "$DEMO_WORK/bin/ssh"
  pause 2
  run " export OVERBRIDGE_NEXT=1 OVERBRIDGE_NO_SERVER=1 OVERBRIDGE_NAME=shop GIT_SSH_COMMAND=$DEMO_WORK/bin/ssh; cd $api; overbridge config check >/dev/null 2>&1; clear"
  pause 1
  run "overbridge gh pr merge 7 --squash"
  pause 12
}

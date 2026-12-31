# A terminal demo: a check waits for the workspace's inbox messages. `just demo-tui cli-check-inbox`.
kind=tui
description="In a terminal, overbridge check is refused while the workspace has an unacknowledged message, and runs once it is acknowledged."
poster_at_seconds=10

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge" "$OVERBRIDGE_ROOT/shop"
  printf '{"version":1,"workspaces":{"shop":{"repos":{"api":{"branch":"main"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  git clone -q "$DEMO_WORK/src/api" "$OVERBRIDGE_ROOT/shop/api"
  overbridge() { "$DEMO_WORK/bin/overbridge" "$@"; }
  overbridge inbox push --ws shop --category message --id m1 --summary 'keep the old endpoint until Friday' >/dev/null
  pause 2
  run " export OVERBRIDGE_NEXT=1 OVERBRIDGE_NO_SERVER=1 OVERBRIDGE_NAME=shop; cd $OVERBRIDGE_ROOT/shop/api; clear"
  pause 1
  run "overbridge check api -- git status --short"
  pause 7
  run "overbridge inbox read"
  pause 5
  run "overbridge inbox ack m1"
  pause 3
  run "overbridge check api -- git status --short"
  pause 6
}

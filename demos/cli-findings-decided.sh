# A terminal demo: an undecided review finding holds back a pull request. `just demo-tui cli-findings-decided`.
kind=tui
description="In a terminal, overbridge gh pr create refuses a branch with an undecided review finding, names it and says how to decide it."
poster_at_seconds=10

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge/findings" "$OVERBRIDGE_ROOT/shop"
  printf '{"version":1,"workspaces":{"shop":{"repos":{"api":{"branch":"feat-login"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  git clone -q "$DEMO_WORK/src/api" "$OVERBRIDGE_ROOT/shop/api"
  git -C "$OVERBRIDGE_ROOT/shop/api" switch -qc feat-login
  printf '{"kind":"finding","id":"a1b2c3d4","at":1,"ws":"shop","repo":"api","branch":"feat-login","file":"src/login.rs","line":42,"severity":"major","summary":"the token is never checked"}\n' >"$OVERBRIDGE_ROOT/.overbridge/findings/shop.jsonl"
  pause 2
  run " export OVERBRIDGE_NEXT=1 OVERBRIDGE_NO_SERVER=1; cd $OVERBRIDGE_ROOT/shop/api; clear"
  pause 1
  run "overbridge gh pr create --fill"
  pause 10
}

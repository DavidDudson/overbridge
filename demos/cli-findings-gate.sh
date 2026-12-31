# A terminal demo: an undecided review finding holds back a merge of a named PR. `just demo-tui cli-findings-gate`.
kind=tui
description="In a terminal, merging a pull request by number, or with the window's merge action, is refused while its head branch has an undecided review finding."
poster_at_seconds=31

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge/findings" "$OVERBRIDGE_ROOT/shop" "$DEMO_WORK/stub"
  printf '{"version":1,"workspaces":{"shop":{"repos":{"api":{"branch":"main"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  git clone -q "$DEMO_WORK/src/api" "$OVERBRIDGE_ROOT/shop/api"
  printf '{"kind":"finding","id":"a1b2c3d4","at":1,"ws":"shop","repo":"api","branch":"feat-login","file":"src/login.rs","line":42,"severity":"major","summary":"the token is never checked"}\n' >"$OVERBRIDGE_ROOT/.overbridge/findings/shop.jsonl"
  cat >"$DEMO_WORK/stub/gh" <<'STUB'
#!/bin/sh
case "$1 $2" in
"pr view") echo '{"headRefName":"feat-login","number":12}' ;;
"pr list") echo '[]' ;;
*) exit 1 ;;
esac
STUB
  chmod +x "$DEMO_WORK/stub/gh"
  pause 2
  run " export OVERBRIDGE_NEXT=1 OVERBRIDGE_NO_SERVER=1 PATH=$DEMO_WORK/stub:\$PATH; cd $OVERBRIDGE_ROOT/shop/api; clear"
  pause 1
  run "overbridge gh pr merge 12 --squash"
  pause 6
  run "overbridge prs act merge acme/api#12 --head 1f3a9c2"
  pause 8
}

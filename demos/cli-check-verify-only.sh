# A terminal demo: real commands against throwaway repos. `just demo-tui cli-check-verify-only`.
kind=tui
description="In a terminal, a check marked verify-only passes in one workspace and overbridge check reuses that pass in a second workspace."
poster_at_seconds=26

play() {
  # two workspaces holding the same files, written directly: they are setup, not the story
  local name app
  for name in cart search; do
    app=$OVERBRIDGE_ROOT/$name/webshop
    mkdir -p "$app"
    printf 'version: 1\ncheck-inputs:\n  grep -c name app.json: [app.json]\ncheck-verify-only:\n  - grep -c name app.json\n' >"$app/overbridge.yml"
    printf '{ "name": "webshop" }\n' >"$app/app.json"
    git -C "$app" init -q
    git -C "$app" add -A
    git -C "$app" commit -q -m init
  done
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge"
  printf '{"version":1,"workspaces":{"cart":{"repos":{"webshop":{"branch":"main"}}},"search":{"repos":{"webshop":{"branch":"main"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  pause 2
  run " clear; cat ws/cart/webshop/overbridge.yml"
  pause 3
  run "cd ws/cart/webshop && overbridge check -- grep -c name app.json"
  pause 4
  run "cd ../../search/webshop && overbridge check -- grep -c name app.json"
  pause 5
}

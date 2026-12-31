# A terminal demo: see which providers a repo uses, and switch one off. `just demo-tui cli-providers`.
kind=tui
description="In a terminal, overbridge providers ls shows which providers a checkout uses and why, and a providers entry switches one off."
poster_at_seconds=23

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge" "$OVERBRIDGE_ROOT/shop"
  printf '{"version":1,"workspaces":{"shop":{"repos":{"api":{"branch":"main"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  git clone -q "$DEMO_WORK/src/api" "$OVERBRIDGE_ROOT/shop/api"
  local api="$OVERBRIDGE_ROOT/shop/api"
  git -C "$api" remote set-url origin https://github.com/acme/api.git
  mkdir -p "$api/.github/workflows"
  printf '{"devDependencies":{"typescript":"5"}}' >"$api/package.json"
  touch "$api/.github/workflows/ci.yml" "$api/.coderabbit.yaml"
  overbridge() { "$DEMO_WORK/bin/overbridge" "$@"; }
  pause 2
  run " export OVERBRIDGE_NO_SERVER=1 OVERBRIDGE_NAME=shop; cd $api; clear"
  pause 1
  run "overbridge providers ls"
  pause 8
  run "printf 'providers:\\n  typescript:\\n    enabled: false\\n' >>overbridge.yml"
  pause 3
  run "overbridge providers ls"
  pause 8
}

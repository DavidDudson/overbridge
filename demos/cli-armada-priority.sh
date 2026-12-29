# A terminal demo: armada priority on armada files seeded here. `just demo-tui cli-armada-priority`.
kind=tui
description="In a terminal, overbridge armada ls lists two armadas, and overbridge armada priority puts one ahead of the other."
poster_at_seconds=10

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge/armada"
  printf '%s' '{"name":"night","items":[{"repo":"webshop","id":"12","title":"Checkout button"}]}' >"$OVERBRIDGE_ROOT/.overbridge/armada/night.json"
  printf '%s' '{"name":"hotfix","items":[{"repo":"api","id":"7","title":"Rate limit"}]}' >"$OVERBRIDGE_ROOT/.overbridge/armada/hotfix.json"
  pause 3
  run "overbridge armada ls"
  pause 3
  run "overbridge armada priority hotfix 1"
  pause 3
  run "overbridge armada ls"
  pause 5
}

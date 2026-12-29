# A terminal demo: a finished armada closes itself, on an armada file seeded here. `just demo-tui cli-armada-close`.
kind=tui
description="In a terminal, a pass of overbridge armada tick closes an armada whose items have all landed, and overbridge armada ls --closed keeps its record."
poster_at_seconds=13

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge/armada"
  printf '%s' '{"name":"night","items":[{"repo":"webshop","id":"12","title":"Checkout button","status":"merged"},{"repo":"api","id":"7","title":"Rate limit","status":"dropped"}]}' >"$OVERBRIDGE_ROOT/.overbridge/armada/night.json"
  pause 3
  run "overbridge armada ls"
  pause 2
  run "overbridge armada tick"
  pause 3
  run "overbridge armada ls --closed"
  pause 3
  run "overbridge armada status night"
  pause 5
}

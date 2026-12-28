# A terminal demo: a pause on an armada file seeded here. `just demo-tui cli-armada-pause`.
kind=tui
description="In a terminal, overbridge armada pause pauses an armada of two items, and overbridge armada status shows it paused until it is resumed."
poster_at_seconds=12

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge/armada"
  printf '%s' '{"name":"night","items":[{"repo":"webshop","id":"12","title":"Checkout button"},{"repo":"api","id":"7","title":"Rate limit","after":["webshop#12"]}]}' >"$OVERBRIDGE_ROOT/.overbridge/armada/night.json"
  pause 3
  run " export OVERBRIDGE_NEXT=1"
  pause 1
  run "overbridge armada pause night"
  pause 3
  run "overbridge armada status night"
  pause 4
  run "overbridge armada resume night"
  pause 3
}

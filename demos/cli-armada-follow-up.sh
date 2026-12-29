# A terminal demo: a ticket an armada workspace files joins the armada. The armada is seeded here and
# gh is a stub. `just demo-tui cli-armada-follow-up`.
kind=tui
description="In a terminal, overbridge item create from an armada workspace files a ticket that joins the armada and waits on the ticket being worked."
poster_at_seconds=30

play() {
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge/armada"
  printf '%s' '{"name":"night","items":[{"repo":"webshop","id":"12","title":"Checkout button","status":"running","workspace":"checkout"}]}' >"$OVERBRIDGE_ROOT/.overbridge/armada/night.json"
  printf '#!/bin/sh\necho https://github.com/acme/webshop/issues/15\n' >"$DEMO_WORK/bin/gh"
  printf 'version: 1\nproject-management:\n  name: github\n  project: acme/webshop\n' >"$DEMO_WORK/src/webshop/overbridge.yml"
  pause 3
  run "cd src/webshop"
  pause 1
  run "export OVERBRIDGE_NAME=checkout"
  pause 2
  run "overbridge item create --title 'Retry failed payments' --body 'Found on the way' | jq -r .armada"
  pause 5
  run "overbridge armada status night"
  pause 5
}

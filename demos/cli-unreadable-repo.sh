# A terminal demo: real commands against throwaway repos and a stand-in gh. `just demo-tui cli-unreadable-repo`.
kind=tui
description="In a terminal, a workspace waits on a pull request, and a day after GitHub stops finding the repo its inbox says so."
poster_at_seconds=17

# The stand-in gh answers every read with this reply.
answer() {
  printf '#!/bin/sh\ncat <<REPLY\n%s\nREPLY\n' "$1" >"$DEMO_WORK/bin/gh"
}

play() {
  answer '{"data":{"repository":{"i4":{"__typename":"PullRequest","number":4,"state":"OPEN","headRefOid":"abc123","mergeable":"MERGEABLE"}}}}'
  pause 2
  run " overbridge new checkout-button -r webshop"
  pause 2
  run "overbridge wait checkout-button --until pr-merged:acme/payments#4"
  pause 4
  # off screen: GitHub stops finding the repo, a day goes by and the watch looks again
  answer '{"data":{"repository":null},"errors":[{"type":"NOT_FOUND","path":["repository"],"message":"Could not resolve to a Repository"}]}'
  printf '{"acme/payments":{"since":1}}' >"$OVERBRIDGE_ROOT/.overbridge/unreadable-repos.json"
  overbridge_bin=$DEMO_WORK/bin/overbridge
  PATH=$DEMO_WORK/bin:$PATH "$overbridge_bin" watch effect blockers </dev/null >/dev/null 2>&1
  run "clear # a day later: GitHub no longer finds acme/payments"
  pause 3
  run "overbridge inbox read --peek --ws checkout-button"
  pause 7
  run "overbridge status --all"
  pause 4
}

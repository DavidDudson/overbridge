# A terminal demo: comments on a workspace's PR land on one triage task, one is fixed and one declined. The PR
# list is seeded and gh is a stand-in. `just demo-tui cli-comment-triage`.
kind=tui
description="In a terminal, two review comments land on one triage task; one gets a fix task that is finished with its commit, the other is declined with a reason."
poster_at_seconds=55

export OVERBRIDGE_HOOK_BIN=/bin/true

play() {
  local meta=$OVERBRIDGE_ROOT/.overbridge
  # the server's reap pass would stop the recorder, which carries this root
  printf 'reap: false\n' >"$OVERBRIDGE_ROOT/config.yml"
  printf '#!/bin/sh\nexec sleep 600\n' >"$DEMO_WORK/bin/claude"
  chmod +x "$DEMO_WORK/bin/claude"
  ln -sf "$(dirname "$(readlink -f "$DEMO_WORK/bin/overbridge")")/obd" "$DEMO_WORK/bin/obd"
  cat >"$DEMO_WORK/bin/gh" <<'STUB'
#!/bin/sh
case "$*" in
*"reviewThreads(last:"*)
  cat <<REPLY
{"data":{"p0":{"pullRequest":{"reviewThreads":{"nodes":[{"path":"src/cart.rs","line":42,"comments":{"nodes":[{"id":"c1","url":"https://github.com/acme/webshop/pull/5#discussion_r1","body":"An empty cart still shows the button.","publishedAt":"$(date -u +%Y-%m-%dT%H:%M:%SZ)","viewerDidAuthor":false,"author":{"__typename":"User","login":"sam"}}]}},{"path":"src/price.rs","line":7,"comments":{"nodes":[{"id":"c2","url":"https://github.com/acme/webshop/pull/5#discussion_r2","body":"Should this round up?","publishedAt":"$(date -u +%Y-%m-%dT%H:%M:%SZ)","viewerDidAuthor":false,"author":{"__typename":"User","login":"kim"}}]}}]}}}}}
REPLY
  ;;
*) exit 1 ;;
esac
STUB
  chmod +x "$DEMO_WORK/bin/gh"
  # a failed take still ends the daemon
  trap '"$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  mkdir -p "$meta"
  printf '{"prs":{"at":%s,"rows":[{"repo":"acme/webshop","number":5,"url":"https://github.com/acme/webshop/pull/5","title":"Checkout button","branch":"checkout-button","updatedAt":"%s"}]}}' \
    "$(date +%s000)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" >"$meta/prlist-state.json"
  pause 3
  run "overbridge new checkout-button -r webshop"
  pause 5
  # off screen: the watch takes the pull request, as it does when an agent's turn ends with one open
  sed -i "s#$DEMO_WORK/src/webshop#https://github.com/acme/webshop.git#" "$OVERBRIDGE_ROOT/repos.toml"
  jq 'del(.watchAt) | .workspaces["checkout-button"].repos.webshop={branch:"checkout-button",pr:5} | .watching={"acme/webshop#5":{repo:"webshop",slug:"acme/webshop",branch:"checkout-button",pr:5,ws:"checkout-button",since:(now|todate),noticedAt:(now|todate)}}' \
    "$meta/state.json" >"$meta/state.seed" && mv "$meta/state.seed" "$meta/state.json"
  # a restarted server ticks the watch at once
  PATH=$DEMO_WORK/bin:$PATH "$DEMO_WORK/bin/overbridge" server restart >/dev/null 2>&1
  run "clear # a teammate comments on the pull request"
  pause 15
  run "cd $OVERBRIDGE_ROOT/checkout-button && clear"
  run "overbridge task ls"
  pause 8
  run "overbridge task triage 1 c1 fix"
  pause 3
  run "overbridge task triage 1 c2 decline --note 'Prices are rounded down on purpose'"
  pause 3
  run "overbridge task resolve 1 done"
  pause 2
  run "overbridge task resolve 2 done --commit 1a2b3c4"
  pause 3
  run "clear && overbridge task ls"
  pause 10
  run "cd .. && overbridge rm checkout-button --force"
  pause 4
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

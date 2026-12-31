# A terminal demo: real commands over stub history and CI records. `just demo-tui cli-cost`.
kind=tui
description="In a terminal, overbridge history --by cost adds CI cost to token cost and CI time to agent time per workspace."
poster_at_seconds=8

play() {
  local meta=$OVERBRIDGE_ROOT/.overbridge
  mkdir -p "$meta/ci-jobs" "$meta/history"
  printf 'reap: false\nprices:\n  claude-sonnet-5-5: {input: 3, output: 15, cache-write-5m: 3.75, cache-read: 0.3}\n' >"$OVERBRIDGE_ROOT/config.yml"
  turn() {
    printf '{"kind":"claude","event":"%s","at":%s,"sessionId":"s"}\n' "$@"
  }
  for ws in checkout-button fix-cart; do
    {
      turn UserPromptSubmit 1760000000000
      turn Stop 1760000300000
      printf '{"kind":"usage","at":1760000300000,"input":20000,"output":15000,"cacheRead":900000,"cacheCreate":60000,"calls":4,"models":{"claude-sonnet-5-5":4}}\n'
    } >"$meta/history/$ws.jsonl"
  done
  job() {
    printf '{"repo":"webshop","slug":"o/webshop","ws":"%s","run":%s,"job":%s,"workflow":"CI","name":"%s","labels":["ubuntu-latest"],"startedMs":1760000000000,"endedMs":%s,"result":"success","private":true}\n' "$@"
  }
  job checkout-button 1 11 test 1760000600000 >"$meta/ci-jobs/jobs.jsonl"
  pause 2
  run " clear"
  pause 1
  run "overbridge history --by cost"
  pause 9
}

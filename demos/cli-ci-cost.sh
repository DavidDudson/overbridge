# A terminal demo: real commands over stub CI records. `just demo-tui cli-ci-cost`.
kind=tui
description="In a terminal, overbridge history --by ci lists CI runs, minutes and estimated list price by workspace, then by check category."
poster_at_seconds=9

play() {
  local meta=$OVERBRIDGE_ROOT/.overbridge/ci-jobs
  mkdir -p "$meta"
  job() {
    printf '{"repo":"webshop","slug":"o/webshop","ws":"%s","run":%s,"job":%s,"workflow":"CI","name":"%s","labels":["%s"],"startedMs":1760000000000,"endedMs":%s,"result":"success","private":true}\n' "$@"
  }
  {
    job checkout-button 1 11 lint ubuntu-latest 1760000090000
    job checkout-button 1 12 test ubuntu-latest 1760000600000
    job checkout-button 2 21 typecheck ubuntu-latest 1760000120000
    job fix-cart 3 31 test macos-latest 1760000480000
    job fix-cart 3 32 build big-box 1760000300000
  } >"$meta/jobs.jsonl"
  pause 2
  run " clear"
  pause 1
  run "overbridge history --by ci"
  pause 7
  run "overbridge history --by ci --group check"
  pause 6
}

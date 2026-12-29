# A terminal demo: artifacts ls/view and explore sync are refused from the next major. `just demo-tui cli-removed-screens`.
kind=tui
description="With OVERBRIDGE_NEXT=1, overbridge artifacts ls and explore sync are refused and point at the window."
poster_at_seconds=10

export OVERBRIDGE_HOOK_BIN=/bin/true OVERBRIDGE_NEXT=1

play() {
  pause 2
  press -k Return
  pause 1
  run "overbridge artifacts ls"
  pause 4
  run "overbridge artifacts view plan-1"
  pause 4
  run "overbridge explore sync webshop"
  pause 5
}

# A terminal demo: `overbridge shot diff` on two of the repo's window goldens. `just demo-tui cli-shot-diff`.
kind=tui
description="In a terminal, overbridge shot diff reports the region in which two screenshots of the window differ, then prints identical for a screenshot compared with itself."
poster_at_seconds=13

play() {
  mkdir -p "$OVERBRIDGE_ROOT/cart" "$OVERBRIDGE_ROOT/.overbridge"
  cp "$root/test/gui-golden/full.png" "$OVERBRIDGE_ROOT/cart/before.png"
  cp "$root/test/gui-golden/many.png" "$OVERBRIDGE_ROOT/cart/after.png"
  printf '{"version":1,"workspaces":{"cart":{"repos":{}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  pause 2
  run " clear; cd ws/cart && ls"
  pause 3
  run "overbridge shot diff before.png after.png"
  pause 5
  run "overbridge shot diff before.png before.png"
  pause 5
}

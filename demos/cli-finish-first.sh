# A terminal demo: a check from work closer to shipping goes first, in throwaway repos. `just demo-tui cli-finish-first`.
kind=tui
description="In a terminal, two checks wait in the queue, and the one from the workspace whose PR is in CI runs first though it queued second."
poster_at_seconds=55

play() {
  printf 'check-queue:\n  max-parallel: 1\n' >"$DEMO_WORK/src/webshop/overbridge.yml"
  git -C "$DEMO_WORK/src/webshop" add overbridge.yml
  git -C "$DEMO_WORK/src/webshop" commit -qm "One check at a time"
  run " export OVERBRIDGE_NO_SERVER=1; clear"
  pause 2
  run " overbridge new busy -r webshop >/dev/null; overbridge new fresh -r webshop >/dev/null; overbridge new in-ci -r webshop >/dev/null"
  pause 10
  mkdir -p "$OVERBRIDGE_ROOT/.overbridge/progress"
  printf '%s' '{"stage":"ci"}' >"$OVERBRIDGE_ROOT/.overbridge/progress/in-ci.stage.json"
  run " cd $OVERBRIDGE_ROOT; clear"
  run "env -C busy/webshop overbridge check webshop --quiet -- sleep 22 &"
  pause 1
  run "env -C fresh/webshop overbridge check webshop -- echo fresh work ran &"
  pause 1
  run "env -C in-ci/webshop overbridge check webshop -- echo work in CI ran &"
  pause 20
}

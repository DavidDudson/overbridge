# A terminal demo: real commands against throwaway repos. `just demo-tui cli-handoff-threshold`.
kind=tui
description="In a terminal, overbridge phase asks for a handoff once context use is above the configured percentage."
poster_at_seconds=11

play() {
  # the workspace, the setting and the context reading the statusline writes are setup, not the story
  mkdir -p "$OVERBRIDGE_ROOT/checkout-button/webshop" "$OVERBRIDGE_ROOT/.overbridge/context"
  printf '{"version":1,"workspaces":{"checkout-button":{"repos":{"webshop":{"branch":"main"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
  printf '{"at":%s,"pct":82}' "$(date +%s%3N)" >"$OVERBRIDGE_ROOT/.overbridge/context/checkout-button.json"
  printf 'work:\n  handoff:\n    context-pct: 70\n' >>"$OVERBRIDGE_ROOT/config.yml"
  pause 2
  run " clear; tail -3 ws/config.yml"
  pause 3
  run "cd ws/checkout-button && overbridge phase implement"
  pause 7
}

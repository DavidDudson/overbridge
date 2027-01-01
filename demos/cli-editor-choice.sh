# A terminal demo: real commands against throwaway repos. `just demo-tui cli-editor-choice`.
kind=tui
description="In a terminal, the root config.yml names the editor for simple edits and the IDE, overbridge config check accepts it and refuses an editor that is not a command."
poster_at_seconds=12

play() {
  printf 'editor: nvim\ndefaults:\n  ide: zed\n' >"$OVERBRIDGE_ROOT/config.yml"
  pause 2
  run " clear; cat ws/config.yml"
  pause 4
  run "overbridge config check"
  pause 4
  run "sed -i 's/nvim/[nvim]/' ws/config.yml"
  pause 2
  run "overbridge config check"
  pause 5
}

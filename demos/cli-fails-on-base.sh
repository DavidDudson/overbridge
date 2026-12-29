# A terminal demo: real commands against throwaway repos. `just demo-tui cli-fails-on-base`.
kind=tui
description="In a terminal, overbridge check --fails-on-base runs a bug-fix test on the branch and again on the base code, and reports it proven."
poster_at_seconds=26

commit() { git -C "$1" add -A && git -C "$1" commit -q -m "$2"; }

# Silent: a repo whose total is wrong on main.
seed_bug() {
  local repo=$DEMO_WORK/src/webshop
  mkdir -p "$repo/src"
  printf '[package]\nname = "webshop"\nversion = "0.0.0"\nedition = "2024"\n\n[workspace]\n' >"$repo/Cargo.toml"
  printf '/target\nCargo.lock\n' >"$repo/.gitignore"
  echo 'pub fn total(price: u32, count: u32) -> u32 { price + count }' >"$repo/src/lib.rs"
  commit "$repo" "add total"
}

# Silent: a workspace holding the repo, with the fix and its test on its branch.
fix_bug() {
  local tree=$OVERBRIDGE_ROOT/fix-total/webshop
  git clone -q "$DEMO_WORK/src/webshop" "$tree"
  git -C "$tree" checkout -q -b fix-total
  mkdir -p "$tree/tests"
  echo 'pub fn total(price: u32, count: u32) -> u32 { price * count }' >"$tree/src/lib.rs"
  printf '#[test]\nfn three_at_five() {\n    assert_eq!(webshop::total(5, 3), 15);\n}\n' >"$tree/tests/total.rs"
  commit "$tree" "fix total"
  echo '{"version":1,"workspaces":{"fix-total":{"repos":{"webshop":{"branch":"fix-total"}}}}}' >"$OVERBRIDGE_ROOT/.overbridge/state.json"
}

play() {
  seed_bug
  fix_bug
  pause 1
  run " cd ws/fix-total && clear"
  run "git -C webshop show --stat --oneline"
  pause 4
  run "clear && overbridge check webshop --fails-on-base -- cargo test -q --test total"
  pause 12
}

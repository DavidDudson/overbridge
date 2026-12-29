kind=tui
description="In a terminal, overbridge check splits a cargo test over two packages into one check per package and reports each result."
poster_at_seconds=30

if [ -n "${DEMO_WORK:-}" ]; then
  (
    cd "$DEMO_WORK/src/webshop" || exit 1
    printf '[workspace]\nmembers = ["cart", "checkout"]\nresolver = "2"\n' >Cargo.toml
    for name in cart checkout; do
      mkdir -p "$name/src"
      printf '[package]\nname = "%s"\nversion = "0.1.0"\nedition = "2021"\n' "$name" >"$name/Cargo.toml"
      printf '#[test]\nfn totals() {}\n' >"$name/src/lib.rs"
    done
    printf 'target\n' >.gitignore
    cargo generate-lockfile --offline -q || exit 1
    echo 'check-split: true' >overbridge.yml
    git add -A
    git commit -q -m packages
  ) >"$DEMO_WORK/setup.log" 2>&1 || {
    cat "$DEMO_WORK/setup.log" >&2
    exit 1
  }
fi

play() {
  printf '#!/bin/sh\nexit 0\n' >"$DEMO_WORK/bin/claude"
  chmod +x "$DEMO_WORK/bin/claude"
  printf 'reap: false\n' >"$DEMO_WORK/ws/config.yml"
  trap '"$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  pause 2
  run " overbridge new checkout-button -r webshop && clear"
  pause 4
  run " cd ws/checkout-button/webshop && clear"
  pause 2
  run "overbridge check webshop --quiet -- cargo test -p cart -p checkout"
  pause 12
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

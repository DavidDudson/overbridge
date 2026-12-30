kind=tui
description="In a terminal, overbridge check refuses eslint over the whole project, then lints only the changed file with typed rules off."
poster_at_seconds=24

if [ -n "${DEMO_WORK:-}" ]; then
  (
    cd "$DEMO_WORK/src/webshop" || exit 1
    mkdir -p node_modules/eslint
    echo '{}' >package.json
    echo 'export default [];' >eslint.config.mjs
    echo '{"name":"eslint","main":"index.js"}' >node_modules/eslint/package.json
    cat >node_modules/eslint/index.js <<'JS'
exports.ESLint = class {
  async isPathIgnored() { return false; }
  async calculateConfigForFile() { return { plugins: {} }; }
  async lintFiles(files) { this.files = files; return [{ errorCount: 1 }]; }
  async loadFormatter() {
    return { format: () => this.files[0] + "\n  1:22  error  'items' is not defined  no-undef" };
  }
};
JS
    git add -A
    git commit -q -m app
  ) >"$DEMO_WORK/setup.log" 2>&1 || {
    cat "$DEMO_WORK/setup.log" >&2
    exit 1
  }
fi

play() {
  printf '#!/bin/sh\nexit 0\n' >"$DEMO_WORK/bin/claude"
  chmod +x "$DEMO_WORK/bin/claude"
  printf 'reap: false\ndefaults:\n  check-scope:\n    lint: changed\n' >"$DEMO_WORK/ws/config.yml"
  trap '"$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true' EXIT
  pause 2
  run " overbridge new cart-total -r webshop && clear"
  pause 4
  run " cd ws/cart-total/webshop && clear"
  pause 2
  run "echo 'export const total = items;' > cart.js"
  pause 2
  run "overbridge check webshop -- eslint ."
  pause 7
  run "overbridge check webshop --changed --targets lint"
  pause 12
  "$DEMO_WORK/bin/overbridge" server stop >/dev/null 2>&1 || true
}

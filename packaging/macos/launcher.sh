#!/bin/sh
# Overbridge.app's executable. Finder passes no shell environment, so it first re-runs itself under the login shell:
# the window, the server and every agent then see the PATH a terminal does. `overbridge gui` starts the server.
if [ "${1:-}" != --in-shell ]; then
  mkdir -p "$HOME/Library/Logs"
  # zsh, bash and fish all take these flags; fish passes no positional parameters to -c, so the path is quoted in.
  exec "${SHELL:-/bin/zsh}" -l -i -c "exec /bin/sh '$0' --in-shell" >"$HOME/Library/Logs/Overbridge.log" 2>&1 </dev/null
fi

alert() {
  printf '%s\n' "$1" >&2
  /usr/bin/osascript -e "display alert \"Overbridge\" message \"$1\"" >/dev/null 2>&1
  exit 1
}

# The Homebrew formula writes its bin folder here; any other install is found on PATH.
bin='@BIN@'
if [ ! -x "$bin/overbridge" ]; then
  found=$(command -v overbridge) || alert "The overbridge command is not on your PATH. Install it, then open Overbridge again."
  bin=$(dirname "$found")
fi
gui="$bin/ob-gui"
[ -x "$gui" ] || gui=$(command -v ob-gui) || alert "ob-gui is not installed. Run overbridge upgrade, then open Overbridge again."

# macOS names the app and draws its Dock icon only for a program inside the bundle, so keep a copy there, renewed after an upgrade.
copy="$(dirname "$0")/ob-gui"
if ! cmp -s "$gui" "$copy"; then
  cp "$gui" "$copy.new" && mv -f "$copy.new" "$copy" || alert "Could not update Overbridge.app. Check that you own it."
fi

OVERBRIDGE_GUI_BIN="$copy" exec "$bin/overbridge" gui

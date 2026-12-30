# A GUI demo: commenting on an element of a page served from this machine. `just demo-gui gui-page-comments`. Needs chromium and
# a built ob-gui-drive.
kind=gui
scenario=full
description="The overbridge window on sample data. A click on a button of the page beside the agent takes a comment, the comment is sent, and it turns Done once the page changes."
poster_at_seconds=12
# ob-gui-drive waits on the window's frame lines
export OB_GUI_FRAMES=1

page() {
  printf '<!doctype html><title>Webshop</title><body style="font:24px sans-serif;margin:40px"><h1>Webshop</h1><p>Blue mug, in stock.</p><button style="font:24px sans-serif;padding:12px 24px;%s">%s</button>' "$1" "$2" \
    >"$DEMO_WORK/page/index.html"
}

# The pointer, in window pixels.
drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/steps"
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/steps" 1280x720 "$DEMO_WORK/app.log" "$DEMO_WORK"
}

play() {
  mkdir -p "$DEMO_WORK/page"
  page "" "Buy"
  python3 -I -m http.server 3000 --bind 127.0.0.1 --directory "$DEMO_WORK/page" >/dev/null 2>&1 &
  local server=$!
  pause 1
  # the stub's app is on port 3000, which another recording may hold
  kill -0 "$server" 2>/dev/null || { echo "port 3000 is taken" >&2; kill "$app" "$rec"; exit 1; }
  press -k Shift_L
  press -M ctrl -k space -m ctrl
  pause 0.3
  press -k b
  pause 5
  press -s 700 -k c
  pause 2
  drive "move 925 477" "wait 1200" "click" "wait 1500"
  type_text "Say what it buys"
  pause 1
  press -k Return
  pause 2
  press -M ctrl -k Return -m ctrl
  pause 3
  page "background:#0a7;color:#fff;border:0;border-radius:8px" "Buy the blue mug"
  press -s 700 -k Escape
  pause 1
  # reload, as a dev server would
  drive "move 930 266" "click" "wait 500"
  pause 5
  kill "$server"
}

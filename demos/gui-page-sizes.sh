# A GUI demo: the browser side's page sizes, on a page served from this machine. `just demo-gui gui-page-sizes`.
# Needs chromium, and ob-gui-drive built beside ob-gui to move the pointer.
kind=gui
scenario=full
description="The overbridge window on sample data. The browser side shows the dev server page beside the agent, and the size menu lays it out at Mobile, then Laptop shrunk to fit, then back to Fill."
poster_at_seconds=9
export OB_GUI_FRAMES=1

# Moves the pointer through the given steps, each a line of an ob-gui-drive step file.
drive() {
  printf '%s\n' "$@" >"$DEMO_WORK/demo.steps"
  "$(dirname "$DEMO_GUI")/ob-gui-drive" "$DEMO_WORK/demo.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

# Picks the size menu's entry drawn at this height.
pick() {
  drive 'move 1130 265' 'click'
  pause 1
  drive "move 1118 $1" 'click' 'move 700 600'
}

play() {
  mkdir -p "$DEMO_WORK/page"
  printf '%s' '<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Webshop</title><body style="font:20px sans-serif;margin:32px"><h1>Webshop</h1><p id="size" style="font-size:40px"></p><script>onresize = () => size.textContent = innerWidth + " × " + innerHeight; onresize()</script>' >"$DEMO_WORK/page/index.html"
  python3 -I -m http.server 3000 --bind 127.0.0.1 --directory "$DEMO_WORK/page" >/dev/null 2>&1 &
  local server=$!
  pause 1
  drive 'move 1155 64' 'click' 'move 700 600'
  pause 3
  pick 390
  pause 3
  pick 334
  pause 3
  pick 306
  pause 2
  kill "$server"
}

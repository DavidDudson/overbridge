# A GUI demo: the browser side on a page served from this machine. `just demo-gui gui-browser`. Needs chromium.
kind=gui
scenario=full
description="The overbridge window on sample data. The leader then b shows the dev server's page beside the agent, the page scrolls, and the same keys bring the diff back."
poster_at_seconds=6

leader_b() {
  press -M ctrl -k space -m ctrl
  pause 0.3
  press -k b
}

play() {
  mkdir -p "$DEMO_WORK/page"
  {
    printf '<!doctype html><title>Webshop</title><body style="font:20px sans-serif;margin:32px"><h1>Webshop</h1>'
    for n in $(seq 1 40); do printf '<p>Product %s, in stock.</p>' "$n"; done
  } >"$DEMO_WORK/page/index.html"
  python3 -I -m http.server 3000 --bind 127.0.0.1 --directory "$DEMO_WORK/page" >/dev/null 2>&1 &
  local server=$!
  pause 1
  press -k Shift_L
  leader_b
  pause 5
  press -k Page_Down
  pause 2
  press -k Page_Down
  pause 3
  leader_b
  pause 2
  kill "$server"
}

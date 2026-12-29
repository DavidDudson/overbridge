# A GUI demo: an agent drives the tab the browser side shows. `just demo-gui gui-shared-browser`. Needs chromium.
kind=gui
scenario=shared-browser
description="The overbridge window on sample data. The leader then b shows the dev server's page beside the agent, then the agent scrolls it, types a search and opens another page, all in the same tab."
poster_at_seconds=9

leader_b() {
  press -M ctrl -k space -m ctrl
  pause 0.3
  press -k b
}

# Plays the agent: a second client on the workspace's browser socket.
agent() {
  python3 -I - <<'PY'
import glob, json, os, socket, time

# only the sample workspace's socket, never another browser's
[path] = glob.glob(f"/tmp/overbridge-cdp-{os.getuid()}/*@ws1.sock")
conn = socket.socket(socket.AF_UNIX)
conn.settimeout(10)
conn.connect(path)
pending = b""
last = 0


def call(method, params=None, session=None):
    global pending, last
    last += 1
    request = {"id": last, "method": method, "params": params or {}}
    if session:
        request["sessionId"] = session
    conn.sendall(json.dumps(request).encode() + b"\0")
    while True:
        while b"\0" not in pending:
            read = conn.recv(65536)
            if not read:
                raise SystemExit("the browser hung up")
            pending += read
        frame, pending = pending.split(b"\0", 1)
        reply = json.loads(frame)
        if reply.get("id") == last:
            return reply.get("result", {})


page = next(t for t in call("Target.getTargets")["targetInfos"] if t["type"] == "page")
tab = call("Target.attachToTarget", {"targetId": page["targetId"], "flatten": True})["sessionId"]

for _ in range(6):
    call("Runtime.evaluate", {"expression": "scrollBy(0, 160)"}, tab)
    time.sleep(0.4)
call("Runtime.evaluate", {"expression": "scrollTo(0, 0); document.querySelector('input').focus()"}, tab)
for letter in "desk lamp":
    call("Input.insertText", {"text": letter}, tab)
    time.sleep(0.15)
time.sleep(1)
call("Page.navigate", {"url": "http://127.0.0.1:3000/basket.html"}, tab)
time.sleep(2)
PY
}

play() {
  mkdir -p "$DEMO_WORK/page"
  {
    printf '<!doctype html><title>Webshop</title><body style="font:20px sans-serif;margin:32px"><h1>Webshop</h1><input placeholder="Search" style="font:inherit">'
    for n in $(seq 1 40); do printf '<p>Product %s, in stock.</p>' "$n"; done
  } >"$DEMO_WORK/page/index.html"
  printf '<!doctype html><title>Basket</title><body style="font:20px sans-serif;margin:32px"><h1>Your basket</h1><p>1 desk lamp.</p>' \
    >"$DEMO_WORK/page/basket.html"
  python3 -I -m http.server 3000 --bind 127.0.0.1 --directory "$DEMO_WORK/page" >/dev/null 2>&1 &
  local server=$!
  pause 1
  press -k Shift_L
  leader_b
  pause 4
  agent
  pause 2
  leader_b
  pause 2
  kill "$server"
}

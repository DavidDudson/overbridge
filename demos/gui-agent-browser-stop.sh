# A GUI demo: the user stops an agent that drives the browser, then hands it back. `just demo-gui gui-agent-browser-stop`. Needs chromium.
kind=gui
scenario=shared-browser
description="The overbridge window on sample data. While an agent scrolls, types and opens pages in the browser beside it, the side is outlined and locked and lists each step. Stop takes the browser back, and Let Claude carry on returns it."
poster_at_seconds=10
# the input driver waits on the window's frame lines
export OB_GUI_FRAMES=1

# Where the window draws the two buttons at 1280x720.
stop_at="1238 218"
resume_at="928 566"

click() {
  printf 'move %s\nclick\n' "$1" >"$DEMO_WORK/click.steps"
  "$DEMO_ROOT/target/debug/ob-gui-drive" "$DEMO_WORK/click.steps" "$DEMO_SIZE" "$DEMO_WORK/app.log" "$DEMO_WORK"
}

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



def reply(method, params=None, session=None):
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
        answer = json.loads(frame)
        if answer.get("id") == last:
            return answer


page = next(t for t in call("Target.getTargets")["targetInfos"] if t["type"] == "page")
tab = call("Target.attachToTarget", {"targetId": page["targetId"], "flatten": True})["sessionId"]


def scroll():
    call("Input.dispatchMouseEvent", {"type": "mouseWheel", "x": 100, "y": 200, "deltaX": 0, "deltaY": 160}, tab)


call("Page.navigate", {"url": "http://127.0.0.1:3000/index.html"}, tab)
time.sleep(1.2)
for _ in range(4):
    scroll()
    time.sleep(0.3)
call("Runtime.evaluate", {"expression": "scrollTo(0, 0); document.querySelector('input').focus()"}, tab)
for letter in "desk lamp":
    call("Input.insertText", {"text": letter}, tab)
    time.sleep(0.12)
call("Page.navigate", {"url": "http://127.0.0.1:3000/basket.html"}, tab)

# goes on until the user stops it
for _ in range(60):
    time.sleep(0.5)
    if "error" in reply("Page.captureScreenshot", session=tab):
        break
# and again once the browser is handed back
for _ in range(60):
    time.sleep(0.5)
    if "error" not in reply("Page.navigate", {"url": "http://127.0.0.1:3000/index.html"}, tab):
        break
time.sleep(1)
PY
}
play() {
  # a Stop outlives the browser: clear the one an interrupted run left on the sample workspace
  rm -f /tmp/overbridge-cdp-"$(id -u)"/*@ws1.stop
  mkdir -p "$DEMO_WORK/page"
  {
    printf '<!doctype html><title>Webshop</title><body style="font:20px sans-serif;margin:32px"><h1>Webshop</h1><input placeholder="Search" style="font:inherit">'
    for n in $(seq 1 40); do printf '<p>Product %s, in stock.</p>' "$n"; done
  } >"$DEMO_WORK/page/index.html"
  printf '<!doctype html><title>Basket</title><body style="font:20px sans-serif;margin:32px"><h1>Your basket</h1><p>1 desk lamp.</p>' \
    >"$DEMO_WORK/page/basket.html"
  python3 -I -m http.server 3000 --bind 127.0.0.1 --directory "$DEMO_WORK/page" >/dev/null 2>&1 &
  local server=$!
  # a failed step must not leave the server holding the run open
  trap "kill $server 2>/dev/null || true" EXIT
  pause 1
  press -k Shift_L
  leader_b
  pause 4
  agent &
  local driver=$!
  pause 7
  click "$stop_at"
  pause 4
  click "$resume_at"
  pause 4
  wait "$driver"
}

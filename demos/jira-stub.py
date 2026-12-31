# A throwaway Jira on 127.0.0.1 for the terminal demos: one ticket, kept in memory and printed to ticket.txt.
import json, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

port, out = int(sys.argv[1]), sys.argv[2]
ME = {"accountId": "you"}
fields = {"status": "To Do", "assignee": None, "labels": [], "priority": None, "customfield_1": None, "points": None}


def show():
    who = "you" if fields["assignee"] else "nobody"
    priority = (fields["priority"] or {}).get("name", "-")
    with open(out, "w") as ticket:
        ticket.write(f"PROJ-1  Cart total is wrong\n  status:    {fields['status']}\n  assignee:  {who}\n")
        ticket.write(f"  priority:  {priority}\n  labels:    {', '.join(fields['labels']) or '-'}\n")
        ticket.write(f"  team:      {fields['customfield_1'] or '-'}\n  estimate:  {fields['points'] or '-'}\n")


def status(name):
    return {"name": name, "statusCategory": {"key": "indeterminate"}}


class Jira(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def reply(self, body=None):
        data = json.dumps(body).encode() if body is not None else b""
        self.send_response(200 if data else 204)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def body(self):
        return json.loads(self.rfile.read(int(self.headers["Content-Length"])))

    def do_GET(self):
        path = self.path.split("?")[0]
        if path.endswith("/myself"):
            self.reply(ME)
        elif path.endswith("/transitions"):
            self.reply({"transitions": [{"id": n, "to": status(n)} for n in ("To Do", "In Progress", "In Review")]})
        else:
            held = dict(fields, status=status(fields["status"]), issuetype={"name": "Task"}, project={"key": "PROJ"})
            self.reply({"key": "PROJ-1", "fields": held})

    def do_PUT(self):
        body = self.body()
        if self.path.endswith("/assignee"):
            fields["assignee"] = ME if body.get("accountId") else None
        else:
            fields.update(body.get("fields", {}))
            fields["labels"] += [each["add"] for each in body.get("update", {}).get("labels", [])]
        show()
        self.reply()

    def do_POST(self):
        fields["status"] = self.body()["transition"]["id"]
        show()
        self.reply()


show()
ThreadingHTTPServer(("127.0.0.1", port), Jira).serve_forever()

import { afterAll, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { call } from "../src/server-net";
import { sendAction } from "../src/action-client";

const dir = mkdtempSync(join(tmpdir(), "ac-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

/** A daemon's action route on a real socket: it runs a key once and answers a repeat from the first run. Only the command is faked. */
function daemon(name: string) {
  const sock = join(dir, name);
  const seen = new Map<string, string>();
  const runs: string[] = [];
  const server = createServer((req, res) => {
    let text = "";
    req.on("data", (c) => (text += c));
    req.on("end", () => {
      const body = JSON.parse(text);
      if (body.action === "pr-merge" && !body.humanToken) {
        res.statusCode = 403;
        return void res.end(JSON.stringify({ error: "pr-merge needs the human token" }));
      }
      if (!seen.has(body.idempotencyKey)) {
        runs.push(body.action);
        seen.set(body.idempotencyKey, JSON.stringify({ id: "a1", status: "ok", output: "PR #12 ready for review\n", error: "" }));
      }
      res.end(seen.get(body.idempotencyKey));
    });
  });
  server.listen(sock);
  const via = (method: string, path: string, o: Parameters<typeof call>[2]) => call(method, path, { ...o, sock });

  return { runs, via, close: () => server.close() };
}

describe("action client", () => {
  test("two frontends pressing one key run the action once and both read its answer", async () => {
    const d = daemon("a.sock");
    const args = { ref: "acme/app#12", head: "abc123" };
    const [tui, gui] = await Promise.all([sendAction("pr-ready", args, { key: "k1", client: "tui", call: d.via }), sendAction("pr-ready", args, { key: "k1", client: "gui", call: d.via })]);
    d.close();

    expect(d.runs).toEqual(["pr-ready"]);
    expect(tui).toEqual({ kind: "done", ok: true, running: false, output: "PR #12 ready for review\n", error: "" });
    expect(gui).toEqual(tui);
  });

  test("a merge without the human token is not sent, and with it the daemon runs it", async () => {
    const d = daemon("b.sock");
    const tokenFile = join(dir, "token");
    const args = { ref: "acme/app#12" };

    expect(await sendAction("pr-merge", args, { human: true, tokenFile, call: d.via })).toEqual({ kind: "unreachable" });
    writeFileSync(tokenFile, "secret\n");
    expect((await sendAction("pr-merge", args, { human: true, tokenFile, key: "m1", call: d.via })).kind).toBe("done");
    expect(await sendAction("pr-merge", args, { key: "m2", call: d.via })).toEqual({ kind: "refused", error: "pr-merge needs the human token" });
    d.close();
  });

  test("the request carries the schema version, the caller's identity and a trimmed token", async () => {
    const bodies: Record<string, unknown>[] = [];
    const tokenFile = join(dir, "token2");
    writeFileSync(tokenFile, "secret\n");
    const env = { name: process.env.OVERBRIDGE_NAME, tab: process.env.OVERBRIDGE_TAB };
    process.env.OVERBRIDGE_NAME = "w1";
    delete process.env.OVERBRIDGE_TAB;

    try {
      await sendAction("pr-merge", { ref: "acme/app#1" }, { human: true, tokenFile, key: "k", client: "c", cwd: "/w/app", call: async (_m, _p, o) => ((bodies.push(JSON.parse(o.body ?? "{}")), { status: 200, body: '{"id":"a","status":"ok"}' })) });
    } finally {
      for (const [key, value] of [["OVERBRIDGE_NAME", env.name], ["OVERBRIDGE_TAB", env.tab]] as const) {
        if (value === undefined) delete process.env[key];
        else process.env[key] = value;
      }
    }

    expect(bodies).toEqual([{ version: 1, action: "pr-merge", args: { ref: "acme/app#1" }, idempotencyKey: "k", clientId: "c", humanToken: "secret", cwd: "/w/app", env: { OVERBRIDGE_NAME: "w1" } }]);
  });

  test.each([
    [{ status: 200, body: '{"id":"a","status":"running"}' }, { kind: "done", ok: false, running: true, output: "", error: "" }],
    [{ status: 200, body: "garbage" }, { kind: "indeterminate", why: "unreadable answer" }],
    [{ status: 400, body: '{"error":"bad ref"}' }, { kind: "refused", error: "bad ref" }],
    [{ status: 409, body: "stale" }, { kind: "refused", error: "stale" }],
    [{ status: 404, body: "" }, { kind: "unreachable" }],
    [{ status: 405, body: "" }, { kind: "unreachable" }],
    [{ status: 500, body: "" }, { kind: "indeterminate", why: "the daemon answered 500" }],
  ] as const)("a %p answer is %p", async (reply, expected) => {
    expect(await sendAction("watch-toggle", { ref: "acme/app#1" }, { call: async () => reply })).toEqual(expected);
  });

  test("no answer is unreachable before the request was written and final after it", async () => {
    expect(await sendAction("watch-toggle", { ref: "acme/app#1" }, { call: async () => undefined })).toEqual({ kind: "unreachable" });
    expect(await sendAction("watch-toggle", { ref: "acme/app#1" }, { call: async (_m, _p, o) => (o.onSent?.(), undefined) })).toEqual({ kind: "indeterminate", why: "the daemon did not answer" });
  });

  test("a missing daemon is unreachable, so the caller runs the command itself", async () => {
    expect(await sendAction("watch-toggle", { ref: "acme/app#1" }, { call: (m, p, o) => call(m, p, { ...o, sock: join(dir, "none.sock") }) })).toEqual({ kind: "unreachable" });
  });
});

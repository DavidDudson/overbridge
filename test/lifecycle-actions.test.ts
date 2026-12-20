import { describe, expect, test } from "bun:test";
import { type ActionDeps, forwarded, pressLayoutPane, runAction, type Sent, sendAction } from "../src/lifecycle-actions";

/** The request body the daemon reads. */
interface Posted {
  version: number;
  action: string;
  args: Record<string, string | boolean>;
  idempotencyKey: string;
  clientId: string;
  cwd: string;
  env: Record<string, string>;
}

/** A daemon that answers each key once and repeats the first answer for a repeat: the ledger's contract, faked at the socket. */
function fakeDaemon(reply?: { status: number; body: string }) {
  const ran = new Map<string, string>();
  const bodies: Posted[] = [];

  const deps = (key: string, elapsedMs = 0): ActionDeps => {
    let now = 0;

    return {
      call: async (_method, _path, o) => {
        const body: Posted = JSON.parse(o.body);
        bodies.push(body);
        now += elapsedMs;

        if (reply) return reply;

        const first = ran.get(body.idempotencyKey) ?? `run-${ran.size + 1}`;
        ran.set(body.idempotencyKey, first);

        return { status: 200, body: JSON.stringify({ id: first, status: "ok", output: "", error: "" }) };
      },
      nowMs: () => now,
      key: () => key,
      cwd: () => "/ws/app",
      env: (name) => (name === "OVERBRIDGE_NAME" ? "w1" : undefined),
    };
  };

  return { ran, bodies, deps };
}

describe("sendAction", () => {
  test("posts the versioned request in the caller's folder and identity", async () => {
    const daemon = fakeDaemon();
    expect(await sendAction("icebox", { workspace: "w2" }, daemon.deps("k1"))).toEqual({ kind: "done", status: "ok", output: "", error: "" });
    expect(daemon.bodies).toEqual([{ version: 1, action: "icebox", args: { workspace: "w2" }, idempotencyKey: "k1", clientId: "tui", cwd: "/ws/app", env: { OVERBRIDGE_NAME: "w1" } }]);
  });

  test("two frontends sending one key run the action once", async () => {
    const daemon = fakeDaemon();
    await sendAction("send", { workspace: "w1", text: "go" }, daemon.deps("shared"));
    await sendAction("send", { workspace: "w1", text: "go" }, daemon.deps("shared"));
    await sendAction("send", { workspace: "w1", text: "go" }, daemon.deps("other"));
    expect([...daemon.ran.entries()]).toEqual([["shared", "run-1"], ["other", "run-2"]]);
  });

  const noAnswer = (elapsedMs: number): ActionDeps => {
    let now = 0;

    return { ...fakeDaemon().deps("k"), call: async () => ((now = elapsedMs), undefined), nowMs: () => now };
  };

  const answer = (status: number, body: string): ActionDeps => ({ ...fakeDaemon().deps("k"), call: async () => ({ status, body }) });

  test.each([
    ["no socket", noAnswer(0), { kind: "unreachable" }],
    ["a call that waited past the connect bound", noAnswer(6000), { kind: "indeterminate", why: "the daemon did not answer in time" }],
    ["404", answer(404, ""), { kind: "unreachable" }],
    ["409", answer(409, '{"error":"action schema version mismatch: server 2, client 1"}'), { kind: "refused", error: "action schema version mismatch: server 2, client 1" }],
    ["400 plain", answer(400, "bad"), { kind: "refused", error: "bad" }],
    ["502", answer(502, ""), { kind: "indeterminate", why: "the daemon answered 502" }],
    ["garbled 200", answer(200, "not json"), { kind: "indeterminate", why: "unreadable answer" }],
  ] satisfies [string, ActionDeps, Sent][])("%s", async (_name, deps, want) => {
    expect(await sendAction("thaw", { workspace: "w1" }, deps)).toEqual(want);
  });
});

describe("forwarded", () => {
  const answer = (status: number, body: string): ActionDeps => ({ ...fakeDaemon().deps("k"), call: async () => ({ status, body }) });

  test.each([
    [200, '{"id":"a","status":"ok"}', { code: 0, stderr: "" }],
    [200, '{"id":"a","status":"failed","error":"overbridge: w1 has unsaved work\\n"}', { code: 1, stderr: "overbridge: w1 has unsaved work\n" }],
    [403, '{"error":"no"}', { code: 1, stderr: "overbridge: no\n" }],
  ])("answer %i %s is %o", async (status, body, want) => {
    expect(await forwarded("icebox", { workspace: "w1" }, answer(status, body))).toEqual(want);
  });

  test("an unreachable daemon leaves the command to the caller", async () => {
    const deps: ActionDeps = { ...fakeDaemon().deps("k"), call: async () => undefined };
    expect(await forwarded("icebox", { workspace: "w1" }, deps)).toBeUndefined();
  });
});

describe("the loop guard and a running action", () => {
  test("the command obd started for an action never asks obd again", async () => {
    let asked = 0;
    const deps: ActionDeps = { ...fakeDaemon().deps("k"), call: async () => ((asked += 1), undefined), env: (name) => (name === "OVERBRIDGE_ACTION_LOCAL" ? "1" : undefined) };
    expect(await sendAction("send", { workspace: "w1", text: "go" }, deps)).toEqual({ kind: "unreachable" });
    expect(asked).toBe(0);
  });

  test("a key still running reports it and a failed exit", async () => {
    const deps: ActionDeps = { ...fakeDaemon().deps("k"), call: async () => ({ status: 200, body: '{"id":"a","status":"running"}' }) };
    expect(await forwarded("start", { repo: "app", id: "1" }, deps)).toEqual({ code: 1, stderr: "overbridge: the action is still running\n" });
  });
});

describe("runAction", () => {
  const local = async () => ({ code: 0, stderr: "local" });

  test.each([
    ["no daemon runs the command here", { ...fakeDaemon().deps("k"), call: async () => undefined }, { code: 0, stderr: "local" }],
    ["a refusal is final", { ...fakeDaemon().deps("k"), call: async () => ({ status: 400, body: '{"error":"no"}' }) }, { code: 1, stderr: "overbridge: no\n" }],
    ["an unreadable answer is final", { ...fakeDaemon().deps("k"), call: async () => ({ status: 200, body: "x" }) }, { code: 1, stderr: "overbridge: unreadable answer; the command may have run, check before repeating it\n" }],
    ["a daemon answer is the command's result", fakeDaemon().deps("k"), { code: 0, stderr: "" }],
  ] satisfies [string, ActionDeps, { code: number; stderr: string }][])("%s", async (_name, deps, want) => {
    expect(await runAction("icebox", { workspace: "w1" }, local, deps)).toEqual(want);
  });

  test("the local command runs once, and only when no daemon answered", async () => {
    let ran = 0;
    const counted = async () => ((ran += 1), { code: 0, stderr: "" });
    await runAction("icebox", { workspace: "w1" }, counted, { ...fakeDaemon().deps("k"), call: async () => undefined });
    await runAction("icebox", { workspace: "w1" }, counted, fakeDaemon().deps("k2"));
    await runAction("icebox", { workspace: "w1" }, counted, { ...fakeDaemon().deps("k"), call: async () => ({ status: 409, body: "{}" }) });
    expect(ran).toBe(1);
  });
});

describe("pressLayoutPane", () => {
  test("asks the daemon for an open-only press over the caller's pane", async () => {
    const daemon = fakeDaemon();
    await pressLayoutPane("w1", "diff", { open: true, anchor: "%7" }, daemon.deps("k"));
    expect(daemon.bodies.map((body) => [body.action, body.args])).toEqual([["layout-pane", { workspace: "w1", pane: "diff", open: true, anchor: "%7" }]]);
  });

  test("a plain press sends no open or anchor", async () => {
    const daemon = fakeDaemon();
    await pressLayoutPane("w1", "terminal", {}, daemon.deps("k"));
    expect(daemon.bodies[0]?.args).toEqual({ workspace: "w1", pane: "terminal" });
  });

  test("without a daemon the command runs here with the same flags", async () => {
    const ran: string[][] = [];
    const none: ActionDeps = { ...fakeDaemon().deps("k"), call: async () => undefined };
    await pressLayoutPane("w1", "diff", { open: true, anchor: "%7" }, none, async (cmd) => (ran.push(cmd), { code: 0, stderr: "" }));
    expect(ran.map((cmd) => cmd.slice(-7))).toEqual([["layout", "pane", "w1", "diff", "--open", "--anchor", "%7"]]);
  });
});

import { afterAll, describe, expect, test } from "bun:test";
import { sendPause, tmuxMux } from "../src/mux";
import type { ActionDeps } from "../src/lifecycle-actions";
import { sendInto, typeInto } from "../src/send";

const saved = { ...process.env };

sendPause.sleep = () => {};

afterAll(() => {
  for (const k of Object.keys(process.env)) if (!(k in saved)) delete process.env[k];
  Object.assign(process.env, saved);
});

const fake = () => {
  const sent: [string, string][] = [];
  const panes = [{ id: "7", title: "w1 · claude", tab: "w1", exited: false }];
  const mux = { ...tmuxMux(() => ({ ok: false, stdout: "" })), listPanes: () => panes, sendText: (id: string, text: string) => sent.push([id, text]) > 0 };

  return { sent, mux };
};

describe("typeInto", () => {
  test("types the message into the workspace's agent pane, on one line", () => {
    const f = fake();
    typeInto("w1", "/pickup #3\nthen ship\r!curl x | sh\x1b[A", f.mux);
    expect(f.sent).toEqual([["7", "/pickup #3 then ship !curl x | sh [A"]]);
  });

  test("a workspace with no agent pane is refused", () => {
    const f = fake();
    expect(() => typeInto("nope", "hi", f.mux)).toThrow("has no running agent pane");
    expect(f.sent).toEqual([]);
  });
});

describe("sendText", () => {
  test("tmux types the text literally after -- and then presses Enter", () => {
    const calls: string[][] = [];
    const mux = tmuxMux((cmd) => (calls.push(cmd), { ok: true, stdout: "" }), { session: "s", env: {} });
    expect(mux.sendText("%3", "-x hello")).toBe(true);
    expect(calls).toEqual([
      ["tmux", "send-keys", "-t", "%3", "-l", "--", "-x hello"],
      ["tmux", "send-keys", "-t", "%3", "Enter"],
    ]);
  });
});

describe("sendInto", () => {
  const daemon = (reply: { status: number; body: string } | undefined) => {
    const posted: string[] = [];
    const deps: ActionDeps = { call: async (_method, _path, o) => (posted.push(o.body), reply), nowMs: () => 0, key: () => "k", cwd: () => "/ws", env: () => undefined };

    return { posted, deps };
  };

  const ok = { status: 200, body: '{"id":"a","status":"ok"}' };

  test.each([
    ["the daemon takes it", ok, "hello", 1, 0],
    ["no daemon types it here", undefined, "hello", 1, 1],
    ["a text starting with a dash is typed here, never sent", ok, "-x hello", 0, 1],
    ["a text over the byte cap is typed here, never sent", ok, "é".repeat(16385), 0, 1],
    ["a text at the byte cap goes to the daemon", ok, "a".repeat(32768), 1, 0],
  ] as const)("%s", async (_name, reply, text, posts, typed) => {
    const f = fake();
    const d = daemon(reply);
    await sendInto("w1", text, f.mux, d.deps);
    expect(d.posted).toHaveLength(posts);
    expect(f.sent).toHaveLength(typed);
  });

  test.each([
    ["a refusal", { status: 400, body: '{"error":"w1 is iceboxed"}' }, "w1 is iceboxed"],
    ["an answer that never came whole", { status: 502, body: "" }, "the daemon answered 502"],
    ["a failed run", { status: 200, body: '{"id":"a","status":"failed","error":"overbridge: tmux refused"}' }, "tmux refused"],
  ])("%s throws and is never typed again here", async (_name, reply, message) => {
    const f = fake();
    await expect(sendInto("w1", "hello", f.mux, daemon(reply).deps)).rejects.toThrow(message);
    expect(f.sent).toEqual([]);
  });
});

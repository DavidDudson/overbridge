import { describe, expect, test } from "bun:test";
import { tmuxMux } from "../src/mux";
import type { ActionDeps } from "../src/lifecycle-actions";
import { sendInto, typeIntoSession } from "../src/send";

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
    ["the daemon takes it", "hello", 1],
    ["a text at the byte cap goes to the daemon", "a".repeat(32768), 1],
  ] as const)("%s", async (_name, text, posts) => {
    const d = daemon(ok);
    await sendInto("w1", text, d.deps);
    expect(d.posted).toHaveLength(posts);
  });

  test.each([
    ["no daemon answers", undefined, "hello", "w1: obd is not running"],
    ["a text starting with a dash", ok, "-x hello", "starting with a dash is refused"],
    ["a text over the byte cap", ok, "é".repeat(16385), "over 32768 bytes is refused"],
    ["a refusal", { status: 400, body: '{"error":"w1 is iceboxed"}' }, "hello", "w1 is iceboxed"],
    ["an answer that never came whole", { status: 502, body: "" }, "hello", "the daemon answered 502"],
    ["a failed run", { status: 200, body: '{"id":"a","status":"failed","error":"overbridge: tmux refused"}' }, "hello", "tmux refused"],
  ] as const)("%s throws and sends nothing else", async (_name, reply, text, message) => {
    const d = daemon(reply);
    await expect(sendInto("w1", text, d.deps)).rejects.toThrow(message);
    expect(d.posted.length).toBeLessThanOrEqual(1);
  });
});

describe("typeIntoSession", () => {
  const session = (statuses: (number | undefined)[]) => {
    const posts: [string, string][] = [];

    const post = async (_method: string, path: string, o: { body: string }) => {
      posts.push([path, o.body]);
      const status = statuses[posts.length - 1];

      return status === undefined ? undefined : { status, body: "" };
    };

    return { posts, post };
  };

  test("types the flattened message into the agent session, then presses enter", async () => {
    const s = session([200, 200]);
    await typeIntoSession("w1", "/pickup #3\nthen ship", s.post);
    expect(s.posts).toEqual([
      ["/session/agent-w1/input", "/pickup #3 then ship"],
      ["/session/agent-w1/input", "\r"],
    ]);
  });

  test.each([
    ["obd is down", [undefined], "obd is not running"],
    ["no session runs", [404], "has no running agent session; open its tab"],
    ["the write is refused", [500], "obd refused the input"],
    ["the enter is refused", [200, 500], "obd refused the input"],
  ] as const)("%s", async (_name, statuses, message) => {
    await expect(typeIntoSession("w1", "hi", session([...statuses]).post)).rejects.toThrow(message);
  });
});

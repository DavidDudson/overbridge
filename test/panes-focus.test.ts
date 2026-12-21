import { describe, expect, test } from "bun:test";
import { holderNote, type State } from "../src/state";
import { tmuxMux } from "../src/mux";
import type { RunResult } from "../src/util";

const ok = (stdout = ""): RunResult => ({ ok: true, code: 0, stdout, stderr: "" });

describe("a claim refusal", () => {
  const created = "2026-12-01T00:00:00.000Z";
  const removing = { since: created, pid: process.pid };

  test("a claim refusal says when the holder is being removed", () => {
    const s: State = { version: 1, workspaces: { w: { created, repos: {}, removing }, v: { created, repos: {} } } };
    expect(holderNote(s, "w")).toContain("w is being removed");
    expect(holderNote(s, "v")).toBe("");
  });
});

describe("tmux session", () => {
  test("every call targets the session by name, inside or outside tmux", () => {
    for (const env of [{}, { TMUX: "0" }]) {
      const calls: string[][] = [];
      const mux = tmuxMux((cmd) => (calls.push(cmd), ok()), { session: "s", env });
      mux.tabs();
      mux.sessionExists("s");
      expect(calls.map((c) => c.slice(0, 4))).toEqual([
        ["tmux", "list-windows", "-t", "=s"],
        ["tmux", "has-session", "-t", "=s"],
      ]);
    }
  });
});

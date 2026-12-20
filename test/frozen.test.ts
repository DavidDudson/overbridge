import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { frozenRows, renderFrozen } from "../src/frozen";
import { createFrozenController, runThaw } from "../src/frozen-run";
import { withState } from "../src/state";
import type { State } from "../src/state";

const strip = (s: string) => s.replace(/\x1b\[[0-9;]*m/g, "");

const state = {
  version: 1,
  workspaces: {
    live: { created: "2026-11-01T00:00:00Z", repos: { app: { branch: "feat/live" } } },
    newer: { created: "2026-11-01T00:00:00Z", repos: { app: { branch: "feat/b", pr: 12 } }, iceboxed: { since: "2026-11-10T00:00:00Z" } },
    older: { created: "2026-11-01T00:00:00Z", repos: { app: { branch: "feat/a" } }, iceboxed: { since: "2026-11-05T00:00:00Z", dropped: [{ repo: "app", branch: "feat/a" }] } },
  },
} satisfies State;

describe("frozenRows", () => {
  test("lists only iceboxed workspaces, oldest first, with each claim", () => {
    expect(frozenRows(state)).toEqual([
      { ws: "older", since: "2026-11-05T00:00:00Z", claims: ["app:feat/a"], dropped: true, why: "frozen" },
      { ws: "newer", since: "2026-11-10T00:00:00Z", claims: ["app:feat/b #12"], dropped: false, why: "frozen" },
    ]);
  });

  test("a hand-edited since that is not a string still lists, after the rest", () => {
    const broken: State = JSON.parse(JSON.stringify({ ...state, workspaces: { ...state.workspaces, bad: { created: "", repos: {}, iceboxed: { since: 5 } } } }));
    expect(frozenRows(broken).map((r) => r.ws)).toEqual(["older", "newer", "bad"]);
  });

  test("a record that cannot be read shows as unreadable instead of vanishing", () => {
    const broken: State = JSON.parse(JSON.stringify({ ...state, workspaces: { bad: { created: "", repos: { app: null }, iceboxed: { since: "2026-11-01T00:00:00Z" } } } }));
    expect(frozenRows(broken)).toEqual([{ ws: "bad", since: "", claims: ["unreadable record"], dropped: false, why: "frozen" }]);
  });

  test("an empty state lists nothing", () => {
    expect(frozenRows({ version: 1, workspaces: {} })).toEqual([]);
  });
});

describe("renderFrozen", () => {
  const ui = { selected: 0, offset: 0, height: 8, width: 80, message: "", now: Date.parse("2026-11-16T00:00:00Z") };

  test("draws a row per workspace with its age, the legend and the count", () => {
    const out = renderFrozen(frozenRows(state), ui).map(strip);
    expect(out).toHaveLength(8);
    expect(out[2]).toContain("older");
    expect(out[2]).toContain("11d");
    expect(out[2]).toContain("· dropped");
    expect(out[3]).toContain("app:feat/b #12");
    expect(out[6]).toContain("z thaw");
    expect(out[6]).toContain("v tickets");
    expect(out[7]).toContain("2 frozen");
  });

  test("an empty list says how to freeze", () => {
    expect(renderFrozen([], ui).map(strip)[2]).toContain("press z");
  });

  test("an error message replaces the legend", () => {
    expect(renderFrozen([], { ...ui, message: "error: boom" }).map(strip)[6]).toContain("error: boom");
  });
});

describe("runThaw through the daemon", () => {
  const says = (status: number, body: string) => ({ call: async () => ({ status, body }), nowMs: () => 0, key: () => "k", cwd: () => "/ws", env: () => undefined });

  test("an answer from the daemon is the result and no child runs", async () => {
    const calls: string[][] = [];
    const spawn = async (cmd: string[]) => (calls.push(cmd), { code: 0, stderr: "" });
    expect(await runThaw("older", spawn, says(200, '{"id":"a","status":"ok"}'))).toBe("");
    expect(await runThaw("older", spawn, says(400, '{"error":"cannot thaw older: folder taken"}'))).toBe("error: cannot thaw older: folder taken");
    expect(calls).toEqual([]);
  });
});

describe("runThaw", () => {
  test("runs overbridge thaw on the workspace; success clears the message", async () => {
    const calls: string[][] = [];
    expect(await runThaw("older", async (cmd) => (calls.push(cmd), { code: 0, stderr: "" }))).toBe("");
    expect(calls[0]!.slice(-2)).toEqual(["thaw", "older"]);
  });

  test("a refusal becomes an error message", async () => {
    expect(await runThaw("older", async () => ({ code: 1, stderr: "overbridge: cannot thaw older: folder taken\n" }))).toBe("error: cannot thaw older: folder taken");
    expect(await runThaw("older", async () => ({ code: 3, stderr: "" }))).toBe("error: overbridge thaw older failed with exit code 3");
  });
});

describe("createFrozenController", () => {
  let tmp: string;
  const savedRoot = process.env.OVERBRIDGE_ROOT;

  beforeEach(() => {
    tmp = mkdtempSync(join(tmpdir(), "overbridge-frozen-"));
    process.env.OVERBRIDGE_ROOT = tmp;
  });

  afterEach(() => {
    savedRoot === undefined ? delete process.env.OVERBRIDGE_ROOT : (process.env.OVERBRIDGE_ROOT = savedRoot);
    rmSync(tmp, { recursive: true, force: true });
  });

  test("lists the iceboxed workspaces from state and z thaws the selected one", async () => {
    withState((s) => {
      s.workspaces = structuredClone(state.workspaces);
    });
    const thawed: string[] = [];
    const frozen = createFrozenController(async (ws) => (thawed.push(ws), ""));
    frozen.reload();
    expect(frozen.lines(8, 80).map(strip)[2]).toContain("older");
    frozen.key("j", () => {});
    await new Promise<void>((done) => frozen.key("z", done));
    expect(thawed).toEqual(["newer"]);
  });
});

import { describe, expect, test } from "bun:test";
import { addWake, EMPTY_WAKE, settleWake, type WakeCheck, type WakeFile, WakeOutcome } from "../src/check-wake";
import { type WakeDeps, wakeTick } from "../src/check-wake-run";
import { defaultCheckWake } from "../src/project-config";
import { IceboxReason, type State } from "../src/state";
import type { AgentState } from "../src/agent-state";
import type { WorkspaceState } from "../src/state";

const CREATED = "2026-01-01T00:00:00.000Z";

const stateOf = (workspaces: Record<string, Omit<WorkspaceState, "created">>): State => ({
  version: 1,
  workspaces: Object.fromEntries(Object.entries(workspaces).map(([name, w]) => [name, { ...w, created: CREATED }])),
});

const lint: WakeCheck = { repo: "app", command: "nx run a:lint", stamp: "t1", passDir: "" };
const pending = addWake(EMPTY_WAKE, "b1", lint, 0);
const done = settleWake(pending, lint, { exit: 0, outcome: WakeOutcome.Passed, tail: "", endedAtMs: 1 });

interface Fake {
  deps: WakeDeps;
  files: Map<string, WakeFile>;
  delivered: string[];
  thawed: string[];
  iceboxed: string[];
}

function fake(o: { file: WakeFile; state?: State; agent?: AgentState; atMs?: number; paneOpen?: boolean; focused?: string; inSession?: boolean; live?: boolean; nowMs?: number }): Fake {
  const files = new Map([["ws1", o.file]]);
  const delivered: string[] = [];
  const thawed: string[] = [];
  const iceboxed: string[] = [];

  const deps: WakeDeps = {
    config: defaultCheckWake,
    workspaces: () => [...files.keys()],
    read: (ws) => files.get(ws) ?? EMPTY_WAKE,
    update: (ws, fn) => (files.set(ws, fn(files.get(ws) ?? EMPTY_WAKE)), true),
    drop: (ws) => void files.delete(ws),
    state: () => o.state ?? stateOf({ ws1: { repos: {} } }),
    live: () => o.live ?? true,
    agent: () => ({ state: o.agent ?? "idle", atMs: o.atMs ?? 0 }),
    paneOpen: () => o.paneOpen ?? true,
    focused: () => o.focused,
    inSession: () => o.inSession ?? true,
    report: () => "/tmp/report.txt",
    deliver: (ws, prompt) => (delivered.push(`${ws}: ${prompt}`), "sent"),
    thaw: (ws, prompt) => void thawed.push(`${ws}: ${prompt}`),
    icebox: async (ws) => void iceboxed.push(ws),
    now: () => o.nowMs ?? 1_000,
    log: () => {},
    refused: new Map(),
  };

  return { deps, files, delivered, thawed, iceboxed };
}

describe("wakeTick", () => {
  test("types a finished batch into an agent at rest and drops it", async () => {
    const f = fake({ file: done });
    const report = await wakeTick(f.deps);
    expect(report.delivered).toEqual(["ws1"]);
    expect(f.delivered[0]).toContain("1/1 passed");
    expect(f.files.get("ws1")?.batches).toEqual([]);
  });

  test("keeps a finished batch while the agent is mid-turn", async () => {
    const f = fake({ file: done, agent: "busy" });
    expect((await wakeTick(f.deps)).delivered).toEqual([]);
    expect(f.files.get("ws1")?.batches).toHaveLength(1);
  });

  test("thaws a workspace iceboxed for its checks with the results", async () => {
    const f = fake({ file: done, state: stateOf({ ws1: { repos: {}, iceboxed: { since: "x", reason: IceboxReason.CheckWait } } }) });
    expect((await wakeTick(f.deps)).thawed).toEqual(["ws1"]);
    expect(f.thawed[0]).toContain("1/1 passed");
  });

  test("keeps the results of a workspace iceboxed for its checks while no multiplexer can open its tab", async () => {
    const f = fake({ file: done, inSession: false, state: stateOf({ ws1: { repos: {}, iceboxed: { since: "x", reason: IceboxReason.CheckWait } } }) });
    expect((await wakeTick(f.deps)).thawed).toEqual([]);
    expect(f.thawed).toEqual([]);
    expect(f.files.get("ws1")?.batches).toHaveLength(1);
  });

  test("leaves a workspace iceboxed for another reason alone", async () => {
    const f = fake({ file: done, state: stateOf({ ws1: { repos: {}, iceboxed: { since: "x", reason: IceboxReason.Frozen } } }) });
    const report = await wakeTick(f.deps);
    expect([...report.delivered, ...report.thawed, ...report.iceboxed]).toEqual([]);
  });

  test("iceboxes a resting workspace that only waits on checks, unless it is in view", async () => {
    const idleMs = defaultCheckWake().iceboxAfterMinutes * 60_000;
    expect((await wakeTick(fake({ file: pending, atMs: 0, nowMs: idleMs }).deps)).iceboxed).toEqual(["ws1"]);
    expect((await wakeTick(fake({ file: pending, atMs: 0, nowMs: idleMs, focused: "ws1" }).deps)).iceboxed).toEqual([]);
  });

  test("drops the wakes of a workspace that is gone", async () => {
    const f = fake({ file: pending, state: stateOf({}) });
    await wakeTick(f.deps);
    expect(f.files.has("ws1")).toBe(false);
  });

});

describe("wakeTick, delivery failures", () => {
  test("a delivery that fails keeps the batch for the next tick", async () => {
    const f = fake({ file: done });
    f.deps.deliver = () => {
      throw new Error("tmux refused");
    };

    expect((await wakeTick(f.deps)).delivered).toEqual([]);
    expect(f.files.get("ws1")?.batches).toHaveLength(1);
  });

  test("a refused pane is retried with growing gaps until it takes the results", async () => {
    let nowMs = 1_000;
    let attempts = 0;
    const logs: string[] = [];
    const f = fake({ file: done });
    f.deps.now = () => nowMs;
    f.deps.log = (line) => void logs.push(line);
    f.deps.deliver = () => {
      attempts++;
      throw new Error("tmux refused");
    };

    await wakeTick(f.deps);
    await wakeTick(f.deps);
    expect(attempts).toBe(1);

    nowMs += 30_000;
    await wakeTick(f.deps);
    expect(attempts).toBe(2);
    expect(logs.filter((l) => l.includes("tmux refused"))).toHaveLength(1);

    nowMs += 30_000;
    await wakeTick(f.deps);
    expect(attempts).toBe(2);

    nowMs += 30_000;
    f.deps.deliver = (ws, prompt) => (f.delivered.push(`${ws}: ${prompt}`), "sent");
    expect((await wakeTick(f.deps)).delivered).toEqual(["ws1"]);
    expect(f.deps.refused.size).toBe(0);
  });

  test("a refusal streak ends when the agent is busy again, so the next delivery is tried at once", async () => {
    let nowMs = 1_000;
    const f = fake({ file: done });
    f.deps.now = () => nowMs;
    f.deps.deliver = () => {
      throw new Error("tmux refused");
    };

    await wakeTick(f.deps);
    expect(f.deps.refused.size).toBe(1);

    f.deps.agent = () => ({ state: "busy", atMs: 0 });
    await wakeTick(f.deps);
    expect(f.deps.refused.size).toBe(0);
  });

  test("a refused pane is retried at least every 15 minutes", async () => {
    let nowMs = 1_000;
    let attempts = 0;
    const f = fake({ file: done });
    f.deps.now = () => nowMs;
    f.deps.deliver = () => {
      attempts++;
      throw new Error("tmux refused");
    };

    for (let i = 0; i < 12; i++) {
      await wakeTick(f.deps);
      nowMs += 15 * 60_000;
    }

    expect(attempts).toBe(12);
  });

  test("an agent with no readable state still gets its results", async () => {
    const f = fake({ file: done });
    f.deps.agent = () => ({ state: undefined, atMs: undefined });

    expect((await wakeTick(f.deps)).delivered).toEqual(["ws1"]);
  });

  test("does nothing when check-wake is off", async () => {
    const f = fake({ file: done });
    f.deps.config = () => ({ ...defaultCheckWake(), enabled: false });
    expect((await wakeTick(f.deps)).delivered).toEqual([]);
  });
});

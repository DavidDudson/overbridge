import { describe, expect, test } from "bun:test";
import type { ReclaimRecord } from "../src/history";
import type { ProcNode, UsageGroup, UsageSnapshot } from "../src/proc-usage";
import { GroupKind } from "../src/proc-usage";
import { defaultReclaimConfig } from "../src/project-config";
import { emptyReclaimState, type ReclaimState } from "../src/reclaim";
import { reclaimPass, type ReclaimDeps } from "../src/reclaim-run";

const node = (pid: number, label: string, children: ProcNode[] = []): ProcNode => ({ pid, comm: label.split(" ")[0]!, label, cpuPercent: 0, rssKb: 0, elapsedSeconds: 1, children });

const web = (cpu: number): UsageGroup => ({
  name: "web",
  kind: GroupKind.Workspace,
  cpuPercent: cpu,
  rssKb: 1,
  procs: 4,
  roots: [node(10, "claude web", [node(11, "overbridge check web -- nx run web:build", [node(12, "node nx.js run web:build", [node(13, "node ngc.js")])])])],
  subagents: [],
});

function harness(over: Partial<ReclaimDeps> = {}, groups: () => UsageGroup[] = () => [web(8 * 95)]) {
  const killed: [number, string][] = [];
  const told: [string, string][] = [];
  const records: [string, ReclaimRecord][] = [];
  const slept: number[] = [];
  const stubborn = new Set<number>();
  let state: ReclaimState = emptyReclaimState();
  let clock = 0;

  const deps: ReclaimDeps = {
    config: () => ({ ...defaultReclaimConfig(), samples: 2, graceSeconds: 5 }),
    sample: () => ({ snapshot: { at: 1, groups: groups(), cpuSeconds: {} } satisfies UsageSnapshot, cpuMeasured: true }),
    machine: () => ({ cores: 8, memKb: 1e9 }),
    readState: () => state,
    writeState: (s) => {
      state = s;
    },
    protectedPids: () => [13],
    kill: (pid, signal) => killed.push([pid, signal]),
    alive: (pid) => stubborn.has(pid),
    sleep: async (ms) => {
      slept.push(ms);
    },
    record: (ws, r) => records.push([ws, r]),
    tell: (ws, text) => {
      told.push([ws, text]);

      return true;
    },
    // each pass is 20 s after the last
    now: () => (clock += 20_000),
    ...over,
  };

  return { deps, killed, told, records, slept, stubborn, state: () => state };
}

describe("reclaimPass", () => {
  test("ends the heavy tree on the second pass in a row, TERM then KILL for what stays, and tells the agent and the history", async () => {
    const h = harness();
    h.stubborn.add(12);
    expect(await reclaimPass(h.deps)).toMatchObject({ reclaimed: [] });
    expect(h.killed).toEqual([]);
    const report = await reclaimPass(h.deps);
    expect(report?.reclaimed).toMatchObject([{ ws: "web", reason: "cpu", told: true }]);
    // the protected pid (13) is never signalled; the agent (10) and overbridge (11) are not in the tree
    expect(h.killed).toEqual([[12, "SIGTERM"], [12, "SIGKILL"]]);
    expect(h.slept).toEqual([5_000]);
    expect(h.told).toHaveLength(1);
    expect(h.told[0]![0]).toBe("web");
    expect(h.records[0]![1]).toMatchObject({ kind: "reclaim", at: expect.any(Number), reason: "cpu", cpuPercent: 95, procs: 1, killed: ["nx"], told: true });
    expect(h.state().streaks).toEqual({});
  });

  test("a dry run counts nothing and ends nothing", async () => {
    const h = harness();
    await reclaimPass(h.deps, true);
    const report = await reclaimPass(h.deps, true);
    expect(report?.plan.hogs).toEqual([]);
    expect(h.state()).toEqual(emptyReclaimState());
    expect(h.killed).toEqual([]);
  });

  test("off, it clears the streaks and does nothing; with no sample it does nothing", async () => {
    const off = harness({ config: () => ({ ...defaultReclaimConfig(), enabled: false }) });
    expect(await reclaimPass(off.deps)).toBeUndefined();
    expect(off.state().streaks).toEqual({});
    const blind = harness({ sample: () => undefined });
    expect(await reclaimPass(blind.deps)).toBeUndefined();
    expect(blind.killed).toEqual([]);
  });

  test("an agent that cannot be told is recorded as not told", async () => {
    const h = harness({ tell: () => false });
    await reclaimPass(h.deps);
    await reclaimPass(h.deps);
    expect(h.records[0]![1].told).toBe(false);
  });
});

import { describe, expect, test } from "bun:test";
import type { ProcNode, UsageGroup } from "../src/proc-usage";
import { GroupKind } from "../src/proc-usage";
import { defaultReclaimConfig } from "../src/project-config";
import { emptyReclaimState, heavyRoots, isHeavyProc, planReclaim, programOf, reclaimMessage } from "../src/reclaim";
import { reclaimLines, reclaimRows } from "../src/reclaim-stats";
import type { ReclaimRecord } from "../src/history";

const node = (pid: number, label: string, children: ProcNode[] = [], comm = label.split(" ")[0]!): ProcNode => ({ pid, comm, label, cpuPercent: 0, rssKb: 0, elapsedSeconds: 1, children });

/** claude -> bash -> overbridge check -> nx run web:build -> (ngc, esbuild), plus a sibling shell and the tmux pane's zsh. */
const tree = (): ProcNode[] => [
  node(10, "zsh", [
    node(11, "claude ws", [node(12, "bash", [node(13, "overbridge check web -- nx run web:build", [node(14, "node nx.js run web:build", [node(15, "node ngc.js -p tsconfig.json"), node(16, "esbuild --service")])])])]),
  ]),
];

const group = (name: string, kind: UsageGroup["kind"], cpuPercent: number, rssKb: number, roots = tree()): UsageGroup => ({ name, kind, cpuPercent, rssKb, procs: 7, roots, subagents: [] });

const machine = { cores: 8, memKb: 16_000_000 };
const config = { ...defaultReclaimConfig(), samples: 3 };

/** Each pass is 20 s after the last. */
let clock = 0;
const run = (groups: UsageGroup[], state = emptyReclaimState(), cpuMeasured = true, step = 20_000) => planReclaim({ groups, machine, cpuMeasured, config, state, now: (clock += step) });

describe("what is heavy", () => {
  test("programs are read through interpreters and paths", () => {
    expect(programOf("node nx.js run web:build")).toBe("nx");
    expect(programOf("node --max-old-space-size=8192 ng.js build")).toBe("ng");
    expect(programOf("bun test src/a.test.ts")).toBe("bun test");
    expect(programOf("/usr/bin/tsc --noEmit")).toBe("tsc");
    expect(programOf("")).toBeUndefined();
  });

  test("a build tool is heavy; the agent, overbridge, the multiplexer and shells are not", () => {
    for (const label of ["node nx.js run x", "node ngc.js", "tsc --noEmit", "esbuild --service", "bun test a.test.ts", "vitest run", "node karma.js start"]) expect(isHeavyProc(node(1, label))).toBe(true);

    for (const label of ["claude ws", "agy ws", "overbridge check web -- nx run web:build", "bun cli.ts claude ws", "tmux new-session", "zsh", "bash", "node server.js", "git status"]) expect(isHeavyProc(node(1, label))).toBe(false);
  });

  test("only the topmost heavy process of each tree is a root, and it takes its children", () => {
    const roots = heavyRoots({ roots: tree() });
    expect(roots).toHaveLength(1);
    expect(roots[0]).toMatchObject({ pid: 14, procs: 3, pids: [15, 16, 14] });
  });

  test("a protected process below a build (overbridge, the agent) is never in its pid list, but what runs below that still is", () => {
    const nested = [node(14, "node nx.js run web:build", [node(20, "overbridge check web -- x", [node(21, "node ngc.js")]), node(22, "esbuild --service")])];
    expect(heavyRoots({ roots: nested })[0]!.pids).toEqual([21, 22, 14]);
  });
});

describe("planReclaim", () => {
  const hog = () => group("web", GroupKind.Workspace, 8 * 90, 1_000_000);

  test("a blip is left alone: it takes samples passes in a row", () => {
    let plan = run([hog()]);
    expect(plan.hogs).toEqual([]);
    expect(plan.state.streaks.web).toEqual({ cpu: 1, mem: 0 });
    plan = run([hog()], plan.state);
    expect(plan.hogs).toEqual([]);
    plan = run([group("web", GroupKind.Workspace, 10, 1_000_000)], plan.state);
    expect(plan.state.streaks).toEqual({});
    // the streak starts over
    plan = run([hog()], plan.state);
    expect(plan.hogs).toEqual([]);
  });

  test("the third pass in a row over the CPU limit ends the heavy tree, and the count starts again", () => {
    let state = emptyReclaimState();

    for (let i = 0; i < 2; i++) state = run([hog()], state).state;
    const plan = run([hog()], state);
    expect(plan.hogs).toHaveLength(1);
    expect(plan.hogs[0]).toMatchObject({ ws: "web", reason: "cpu", cpuPercent: 90 });
    expect(plan.hogs[0]!.roots.map((r) => r.pid)).toEqual([14]);
    expect(plan.state.streaks).toEqual({});
  });

  test("memory counts too, with its own streak", () => {
    let state = emptyReclaimState();
    const big = () => group("web", GroupKind.Workspace, 10, 14_000_000);

    for (let i = 0; i < 2; i++) state = run([big()], state).state;
    expect(run([big()], state).hogs[0]).toMatchObject({ reason: "memory" });
  });

  test("a call right after another is not another observation, and a streak from long ago has lapsed", () => {
    let plan = run([hog()]);
    expect(plan.state.streaks.web).toEqual({ cpu: 1, mem: 0 });
    const quick = run([hog()], plan.state, true, 1_000);
    expect(quick.state).toBe(plan.state);
    expect(quick.hogs).toEqual([]);
    plan = run([hog()], plan.state);
    // an hour later the old count is not carried over
    const late = run([hog()], plan.state, true, 3_600_000);
    expect(late.state.streaks.web).toEqual({ cpu: 1, mem: 0 });
    expect(late.hogs).toEqual([]);
  });

  test("with no CPU baseline only memory counts", () => {
    let state = emptyReclaimState();

    for (let i = 0; i < 5; i++) state = run([hog()], state, false).state;
    expect(state.streaks).toEqual({});
  });

  test("nothing but a workspace is ever a victim: not an orchestration tab, the server, a stray or a gone workspace", () => {
    const groups = [GroupKind.Orchestration, GroupKind.Server, GroupKind.Session, GroupKind.Stray, GroupKind.Gone].map((k) => group(k === GroupKind.Orchestration ? "@root" : String(k), k, 8 * 99, 15_000_000));
    let state = emptyReclaimState();

    for (let i = 0; i < 6; i++) {
      const plan = run(groups, state);
      expect(plan.hogs).toEqual([]);
      state = plan.state;
    }

    expect(state.streaks).toEqual({});
  });

  test("a workspace over the limit with no build or test process running is not touched", () => {
    const agentOnly = [node(10, "zsh", [node(11, "claude ws", [node(12, "bash")])])];
    let state = emptyReclaimState();

    for (let i = 0; i < 4; i++) {
      const plan = run([group("web", GroupKind.Workspace, 8 * 95, 1, agentOnly)], state);
      expect(plan.hogs).toEqual([]);
      state = plan.state;
    }

    // the streak keeps counting, so the next heavy tree is ended at once
    expect(state.streaks.web!.cpu).toBe(4);
    expect(run([hog()], state).hogs).toHaveLength(1);
  });

  test("another workspace under its limits keeps its own streak", () => {
    const plan = run([hog(), group("api", GroupKind.Workspace, 10, 100)]);
    expect(plan.state.streaks).toEqual({ web: { cpu: 1, mem: 0 } });
  });
});

describe("reclaim message and stats", () => {
  test("the message says what happened and sends the agent to CI or the user", () => {
    const [h] = run([group("web", GroupKind.Workspace, 8 * 90, 1)], { at: 0, streaks: { web: { cpu: 2, mem: 0 } } }).hogs;
    expect(h).toBeDefined();
    const text = reclaimMessage(h!, 3, 20);
    expect(text).toContain("90% of the machine's CPU for 60s");
    expect(text).toContain("force-stopped");
    expect(text).toContain("Do not rerun it locally");
    expect(text).toContain("overbridge pr-checks");
    expect(text).toContain("AskUserQuestion");
    expect(text).not.toMatch(/[\n\r]/);
  });

  const rec = (at: number, reason: ReclaimRecord["reason"], killed = "node nx.js run web:build"): ReclaimRecord => ({ kind: "reclaim", at, reason, cpuPercent: 90, memPercent: 10, procs: 3, killed: [killed], told: true });

  test("rows count each workspace's reclaims in the window, newest first", () => {
    const rows = reclaimRows([
      { ws: "web", records: [rec(100, "cpu"), rec(300, "memory", "tsc"), rec(5, "cpu")] },
      { ws: "api", records: [rec(200, "cpu")] },
      { ws: "idle", records: [] },
    ], 50);

    expect(rows.map((r) => [r.ws, r.count, r.cpu, r.memory, r.last])).toEqual([["web", 2, 1, 1, "tsc"], ["api", 1, 1, 0, "node nx.js run web:build"]]);
    expect(reclaimLines(rows)[0]).toContain("2 reclaims (1 cpu, 1 memory)");
  });
});

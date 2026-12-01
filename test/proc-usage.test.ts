import { describe, expect, test } from "bun:test";
import { cpuShares, formatCpu, formatKb, GroupKind, shortLabel, usageOf, type UsageInput, usageSnapshot, usageTitle } from "../src/proc-usage";
import { agent, pane, procInfo, ROOT, tmuxServer, zellijServer } from "./helpers/proc-info";

const input = (o: Partial<UsageInput> = {}): UsageInput => ({
  procs: [
    tmuxServer(20, "w"),
    pane(21, 20, "sidebar", "a"),
    ...agent(22, 20, "a"),
    procInfo({ pid: 30, ppid: 23, comm: "node", command: "node /x/node_modules/nx/dist/daemon/start.js", cpuPercent: 40, rssKb: 200_000, env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "a" } }),
    pane(24, 20, "sidebar", "@prs"),
    procInfo({ pid: 25, ppid: 20, command: "bun /x/src/cli.ts worklist" }),
    procInfo({ pid: 40, comm: "bun", command: "bun /x/src/cli.ts serve", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "" } }),
    zellijServer(50, "w"),
    pane(51, 50, "sidebar", "a"),
    procInfo({ pid: 60, comm: "node", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "removed" } }),
    procInfo({ pid: 70, comm: "chrome", env: {} }),
  ],
  root: ROOT,
  serverPid: 40,
  liveHost: 20,
  known: new Set(["a"]),
  subagents: (ws) => (ws === "a" ? [{ id: "s1", type: "persona-x", startedMs: 1 }] : []),
  now: 10_000,
  ...o,
});

describe("usageSnapshot", () => {
  const snap = usageSnapshot(input());
  const group = (name: string) => snap.groups.find((g) => g.name === name);

  test("groups a workspace's panes, agent and daemons, with its tree and subagents", () => {
    const a = group("a");
    expect(a).toMatchObject({ kind: GroupKind.Workspace, procs: 4, cpuPercent: 40 });
    expect(a?.roots.map((r) => r.pid).toSorted()).toEqual([21, 22]);
    expect(a?.roots.find((r) => r.pid === 22)?.children[0]?.children[0]?.pid).toBe(30);
    expect(a?.subagents).toEqual([{ id: "s1", type: "persona-x", startedMs: 1 }]);
  });

  test("names orchestration tabs, the shared session panes, the server, strays and gone workspaces", () => {
    expect(group("@prs")?.kind).toBe(GroupKind.Orchestration);
    expect(group("session tmux")).toMatchObject({ kind: GroupKind.Session, procs: 2 });
    expect(group("server")).toMatchObject({ kind: GroupKind.Server, procs: 1 });
    expect(group("stray zellij w (50)")).toMatchObject({ kind: GroupKind.Stray, procs: 2 });
    expect(group("removed")?.kind).toBe(GroupKind.Gone);
  });

  test("leaves out processes of no root", () => {
    expect(snap.groups.flatMap((g) => g.roots).some((r) => r.pid === 70)).toBe(false);
  });

  test("a multiplexer server that runs nothing of this root is no stray", () => {
    const procs = [...input().procs, zellijServer(80, "unrelated"), procInfo({ pid: 81, ppid: 80, env: {} })];
    expect(usageSnapshot(input({ procs })).groups.flatMap((g) => g.roots).some((r) => r.pid === 80)).toBe(false);
  });

  test("an orchestration agent, which blanks OVERBRIDGE_NAME, groups under the tab it started in", () => {
    const procs = [
      ...input().procs,
      procInfo({ pid: 90, ppid: 20, comm: "claude", command: "claude", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "", OVERBRIDGE_TAB: "@root" } }),
      procInfo({ pid: 91, ppid: 90, comm: "rg", command: "rg x", env: { OVERBRIDGE_ROOT: ROOT, OVERBRIDGE_NAME: "", OVERBRIDGE_TAB: "@root" } }),
    ];

    expect(usageSnapshot(input({ procs })).groups.find((g) => g.name === "@root")).toMatchObject({ kind: GroupKind.Orchestration, procs: 2 });
  });

  test("puts strays and gone workspaces first", () => {
    expect(snap.groups.slice(0, 2).map((g) => g.kind)).toEqual([GroupKind.Stray, GroupKind.Gone]);
  });

  test("with no live session known, no server is called a stray", () => {
    expect(usageSnapshot(input({ liveHost: undefined })).groups.some((g) => g.kind === GroupKind.Stray)).toBe(false);
  });
});

describe("cpuShares", () => {
  test("turns CPU seconds gained since the last sample into a share of the wall time", () => {
    const procs = [procInfo({ pid: 1, cpuSeconds: 15, cpuPercent: 99 }), procInfo({ pid: 2, cpuSeconds: 3, cpuPercent: 7 })];
    const shares = cpuShares(procs, { at: 0, groups: [], cpuSeconds: { "1": 10 } }, 10_000);
    expect(shares.get(1)).toBe(50);
    expect(shares.get(2)).toBe(7);
  });

  test("a pid reused by a new process (fewer CPU seconds) keeps the share ps reported", () => {
    const shares = cpuShares([procInfo({ pid: 1, cpuSeconds: 1, cpuPercent: 3 })], { at: 0, groups: [], cpuSeconds: { "1": 10 } }, 10_000);
    expect(shares.get(1)).toBe(3);
  });
});

describe("usageOf", () => {
  test("gives a workspace's totals, and nothing for a group that is not a workspace", () => {
    const snap = usageSnapshot(input());
    expect(usageOf(snap, "a")).toEqual({ cpuPercent: 40, rssKb: 200_000 + 3 * 1024, procs: 4, subagents: 1 });
    expect(usageOf(snap, "server")).toBeUndefined();
    expect(usageOf(undefined, "a")).toBeUndefined();
  });
});

describe("usageTitle", () => {
  test("the workspace's CPU, memory, processes and subagents, then the server's", () => {
    expect(usageTitle(usageSnapshot(input()), "a")).toBe("cpu 40% · 198M · 4 procs · 1 subagent · server 0.0% 1M");
  });

  test("says the server is down when the sample found none, and not sampling when there is no recent sample", () => {
    expect(usageTitle(usageSnapshot(input({ serverPid: undefined, procs: [] })), "a")).toBe("server down");
    expect(usageTitle(undefined, "a")).toBe("server not sampling");
  });
});

describe("formatting", () => {
  test("sizes and shares", () => {
    expect([formatKb(512), formatKb(204_800), formatKb(3 * 1024 * 1024)]).toEqual(["512K", "200M", "3.0G"]);
    expect([formatCpu(0.42), formatCpu(83.4)]).toEqual(["0.4%", "83%"]);
  });

  test("a label drops the executable's path and package folders", () => {
    expect(shortLabel("/usr/bin/node /a/node_modules/.pnpm/nx@1/node_modules/nx/dist/start.js")).toBe("node start.js");
  });

  test("drops control characters, so a label cannot move the cursor or break its row", () => {
    const esc = String.fromCharCode(27);
    expect(shortLabel(`sh -c echo ${esc}[2Jx\ny`)).toBe("sh -c echo [2Jxy");
  });
});

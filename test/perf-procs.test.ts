import { describe, expect, test } from "bun:test";
import { cpuBar, PROC_DEFAULT, procRows, renderProcs } from "../src/perf-procs";
import { GroupKind, type UsageGroup, type UsageSnapshot } from "../src/proc-usage";
import type { SortState } from "../src/table-sort";

const MEM: SortState = { column: "mem", desc: true };

const group = (o: Partial<UsageGroup> & { name: string }): UsageGroup => ({
  kind: GroupKind.Workspace,
  cpuPercent: 1,
  rssKb: 1024,
  procs: 1,
  roots: [{ pid: 10, comm: "claude", label: "claude --name x", cpuPercent: 1, rssKb: 1024, elapsedSeconds: 5, children: [] }],
  subagents: [],
  ...o,
});

const snapshot: UsageSnapshot = {
  at: 0,
  cpuSeconds: {},
  groups: [
    group({ name: "busy", cpuPercent: 80, rssKb: 100 }),
    group({ name: "big", cpuPercent: 2, rssKb: 9_000_000, subagents: [{ id: "s1", type: "persona-x", startedMs: 0 }] }),
    group({ name: "stray tmux w (5)", kind: GroupKind.Stray, cpuPercent: 0 }),
  ],
};

describe("procRows", () => {
  test("one row per group, strays first, then by the sort", () => {
    const names = (sort: SortState) => procRows(snapshot, { tree: false, expanded: new Set(), sort }).map((r) => r.group);
    expect(names(PROC_DEFAULT)).toEqual(["stray tmux w (5)", "busy", "big"]);
    expect(names(MEM)).toEqual(["stray tmux w (5)", "big", "busy"]);
  });

  test("an expanded group shows its process tree and running subagents", () => {
    const rows = procRows(snapshot, { tree: false, expanded: new Set(["big"]), sort: PROC_DEFAULT });
    const big = rows.filter((r) => r.group === "big");
    expect(big.map((r) => r.key)).toEqual(["big", "big:10", "big:sub:s1"]);
    expect(big[2]?.text).toContain("persona-x");
  });

  test("tree mode opens every group, and expanding one then closes it", () => {
    const rows = procRows(snapshot, { tree: true, expanded: new Set(["busy"]), sort: PROC_DEFAULT });
    expect(rows.filter((r) => r.group === "busy")).toHaveLength(1);
    expect(rows.filter((r) => r.group === "big")).toHaveLength(3);
  });
});

describe("renderProcs", () => {
  test("fills the frame to the height, with totals", () => {
    const rows = procRows(snapshot, { tree: false, expanded: new Set(), sort: PROC_DEFAULT });
    const screen = renderProcs(rows, { selected: 0, offset: 0 }, { height: 20, width: 100, windowLabel: "", sort: PROC_DEFAULT }, { snapshot, tree: false, now: 4000 });
    expect(screen).toHaveLength(20);
    expect(screen.join("\n")).toContain("3 processes");
    expect(screen[0]).toContain("4s ago");
  });

  test("the CPU meter fills a cell per tenth of a core, up to its width", () => {
    expect(cpuBar(34)).toBe("[|||       ]");
    expect(cpuBar(400)).toBe("[||||||||||]");
  });
});

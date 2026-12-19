import { describe, expect, test } from "bun:test";
import { cpuPercent, cpuTicks, evaluate, pssMb, treeOf, type Report } from "../tools/bench-browser-lib";

const report: Report = { mode: "headless", chromium: "Chromium 158", procsNoApp: 0, readyMs: 433, procs: 11, pssMb: 434, idleCpuPct: 0.33 };

describe("reading /proc", () => {
  test("cpuTicks adds utime and stime even when the command name holds spaces and parentheses", () => {
    const stat = "4242 (chrome (renderer) x) S 1 4242 4242 0 -1 4194560 100 0 0 0 150 50 0 0 20 0 1 0 100 1000 100 18446744073709551615";
    expect(cpuTicks(stat)).toBe(200);
  });

  test.each([
    [50, 10_000, 5],
    [0, 10_000, 0],
    [1000, 10_000, 100],
  ])("%d ticks over %d ms is %d percent of a core", (ticks, ms, want) => {
    expect(cpuPercent(ticks, ms)).toBe(want);
  });

  test("pssMb reads the Pss line and a missing one is 0", () => {
    expect(pssMb("Rss:    4096 kB\nPss:    2048 kB\nPss_Anon: 1 kB")).toBe(2);
    expect(pssMb("Rss: 1 kB")).toBe(0);
  });

  test("treeOf keeps only the processes of that profile", () => {
    const cmdlines = new Map([
      [1, "chromium --user-data-dir=/p/a --app=x"],
      [2, "chromium --type=renderer --user-data-dir=/p/a"],
      [3, "chromium --user-data-dir=/p/ab"],
      [4, "bash"],
    ]);

    expect(treeOf(cmdlines, "/p/a")).toEqual([1, 2]);
  });
});

describe("evaluate", () => {
  test("swap and hidden rows exist only when the run measured them", () => {
    expect(evaluate(report).map((row) => row.metric)).toEqual(["procsNoApp", "readyMs", "procs", "pssMb", "idleCpuPct"]);
    expect(evaluate({ ...report, swapMs: 16, hiddenIdleCpuPct: 0.3 }).map((row) => row.metric)).toContain("swapMs");
  });

  test("a report within every budget passes", () => {
    expect(evaluate(report).every((row) => row.pass)).toBe(true);
  });

  test("a report exactly at every budget passes", () => {
    const atBudget = { ...report, procsNoApp: 0, readyMs: 600, procs: 12, pssMb: 500, idleCpuPct: 0.5 };

    expect(evaluate(atBudget).every((row) => row.pass)).toBe(true);
  });

  test.each([
    ["procsNoApp", 1],
    ["readyMs", 601],
    ["procs", 13],
    ["pssMb", 501],
    ["idleCpuPct", 0.51],
    ["swapMs", 101],
    ["hiddenIdleCpuPct", 0.6],
  ] as const)("%s over its budget fails only that row", (metric, value) => {
    const failed = evaluate({ ...report, [metric]: value }).filter((row) => !row.pass);
    expect(failed.map((row) => row.metric)).toEqual([metric]);
  });
});

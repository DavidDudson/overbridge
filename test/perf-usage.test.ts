import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileStore } from "../src/history";
import { computeViews } from "../src/history-report";
import { limitLines, limitSummary, listUsage, renderMachine, renderUsage, sparkline, USAGE_DEFAULT } from "../src/perf-usage";
import { LIMITS_KEY, MACHINE_KEY } from "../src/usage-series";
import { gapMsFor, limitsView, machineView, readSeries, SERIES_BUCKETS, usageRows } from "../src/usage-stats";

const MIN = 60_000;
const GAP = gapMsFor(60);

const strip = (s: string) => Bun.stripANSI(s);

const withStore = (fill: (store: ReturnType<typeof fileStore>) => void) => {
  const dir = mkdtempSync(join(tmpdir(), "perf-usage-"));
  const store = fileStore(dir);
  fill(store);
  const series = readSeries(store);
  rmSync(dir, { recursive: true, force: true });

  return series;
};

const sample = (at: number, rssKb: number, cpu = 1, procs = 2) => ({ kind: "usage-sample" as const, at, rssKb, cpu, procs });
const machine = (at: number, cpu: number, extra = {}) => ({ kind: "machine-sample" as const, at, cpu, memUsedPercent: 40, memAvailKb: 600, memTotalKb: 1000, swapUsedPercent: 0, ...extra });

const series = withStore((store) => {
  for (let i = 0; i < 10; i++) {
    store.append("big", sample(i * MIN, 2_000_000 + i, 50));
    store.append("small", sample(i * MIN, 100_000, 2));
    store.append(MACHINE_KEY, machine(i * MIN, 10 * i, { load1: i / 2, psiMemory: i > 7 ? 20 : 0 }));
    store.append(LIMITS_KEY, { kind: "limit-sample" as const, at: i * MIN, fiveHour: { pct: 10 + i, resetsAt: 5 * 3600 }, weekly: { pct: 2, resetsAt: 7 * 86400 } });
  }
});

describe("readSeries", () => {
  test("splits workspaces from the machine and drops other kinds", () => {
    expect([...series.workspaces.keys()].sort()).toEqual(["big", "small"]);
    expect(series.machine).toHaveLength(10);
  });
});

describe("usageRows", () => {
  test("one row per workspace, most memory now first", () => {
    const rows = usageRows(series, 0, 10 * MIN, GAP);

    expect(rows.map((r) => r.ws)).toEqual(["big", "small"]);
    expect(rows[0]!.lastMemKb).toBe(2_000_009);
    expect(rows[0]!.memKb.max).toBe(2_000_009);
    expect(rows[0]!.cpu.avg).toBeCloseTo(50);
    expect(rows[1]!.samples).toBe(10);
  });

  test("a workspace with no sample in the window has no row", () => {
    expect(usageRows(series, 20 * MIN, 30 * MIN, GAP)).toEqual([]);
  });
});

describe("machineView", () => {
  test("stats and a bucketed series", () => {
    const v = machineView(series, 0, 10 * MIN, GAP)!;

    expect(v.stats.cpu!.max).toBe(90);
    expect(v.stats.pressureMs).toBe(2 * MIN);
    expect(v.cpu).toHaveLength(SERIES_BUCKETS);
    expect(v.cpu.filter((c) => c !== null)).toHaveLength(10);
    expect(v.from).toBe(0);
  });

  test("none before the first sample", () => {
    expect(machineView(series, 20 * MIN, 30 * MIN, GAP)).toBeUndefined();
  });
});

describe("usage view", () => {
  const rows = usageRows(series, 0, 10 * MIN, GAP);

  test("sorts by the chosen column and keeps ties in order", () => {
    expect(listUsage(rows, { column: "cpu", desc: false })[0]!.ws).toBe("small");
    expect(listUsage(rows, { column: "ws", desc: false })[0]!.ws).toBe("big");
    expect(listUsage(rows)[0]!.ws).toBe("big");
  });

  test("renders the table, the selected row's detail and the legend within the width", () => {
    const screen = renderUsage(listUsage(rows), { selected: 0, offset: 0, height: 20, width: 100, windowLabel: "1d", windowMs: 86_400_000, sort: USAGE_DEFAULT, now: 10 * MIN }).map(strip);

    expect(screen.length).toBeGreaterThan(8);
    expect(screen.every((l) => l.length <= 100)).toBe(true);
    expect(screen[0]).toContain("Usage");
    expect(screen.join("\n")).toContain("big");
    expect(screen.join("\n")).toContain("1.9G");
    expect(screen.join("\n")).toContain("10 samples");
  });

  test("says why it is empty", () => {
    expect(renderUsage([], { selected: 0, offset: 0, height: 20, width: 100, windowLabel: "1d", windowMs: undefined, sort: undefined }).map(strip).join("\n")).toContain("no samples yet");
  });
});

describe("machine view", () => {
  test("shows numbers and sparklines", () => {
    const text = renderMachine(machineView(series, 0, 10 * MIN, GAP), { height: 20, width: 110, windowLabel: "1d", now: 10 * MIN }).map(strip).join("\n");

    expect(text).toContain("cpu");
    expect(text).toContain("max   90%");
    expect(text).toContain("2m00s under pressure");
    expect(text).toMatch(/[▁-█]/);
  });

  test("says why it is empty", () => {
    expect(renderMachine(undefined, { height: 20, width: 100, windowLabel: "1d" }).map(strip).join("\n")).toContain("no machine samples yet");
  });

  test("sparkline scales, blanks a gap and averages down to the cells it has", () => {
    expect(sparkline([0, 50, 100, null], 100, 10)).toBe("▁▅█ ");
    expect(sparkline([0, 100, 0, 100], 100, 2)).toBe("▅▅");
    expect(sparkline([0, 0, 100, 100], 100, 2)).toBe("▁█");
    expect(sparkline([null, null, 100, 100], 100, 2)).toBe(" █");
  });
});

describe("limits", () => {
  const view = limitsView(series, 0, 10 * MIN, GAP);

  test("readSeries keeps the limits apart from the workspaces", () => {
    expect(series.limits).toHaveLength(10);
    expect([...series.workspaces.keys()]).not.toContain(LIMITS_KEY);
  });

  test("lines per window and the one-line summary", () => {
    const text = limitLines(view, 20, 10 * MIN).map(strip).join("\n");

    expect(text).toContain("session");
    expect(text).toContain("max   19%");
    expect(text).toContain("now 19%");
    expect(text).toContain("weekly");
    expect(limitSummary(view)).toContain("session 19% (peak 19%");
    expect(limitSummary(limitsView({ ...series, limits: [] }, 0, MIN, GAP))).toBe("");
  });

  test("the machine and usage views show them", () => {
    expect(renderMachine(machineView(series, 0, 10 * MIN, GAP), { height: 30, width: 110, windowLabel: "1d", now: 10 * MIN, limits: view }).map(strip).join("\n")).toContain("session");
    expect(renderMachine(undefined, { height: 20, width: 100, windowLabel: "1d", now: 10 * MIN, limits: view }).map(strip).join("\n")).toContain("no machine samples yet");
    expect(renderUsage(usageRows(series, 0, 10 * MIN, GAP), { selected: 0, offset: 0, height: 20, width: 110, windowLabel: "1d", windowMs: undefined, sort: undefined, now: 10 * MIN, limits: view }).map(strip).join("\n")).toContain("limits  session 19%");
  });
});

describe("computeViews", () => {
  test("carries the usage rows and machine of each window", () => {
    const views = computeViews(fileStore(mkdtempSync(join(tmpdir(), "perf-usage-empty-"))), 10 * MIN, { usage: { series: () => series, gapMs: GAP } });
    const day = views["1d"] ?? Object.values(views)[0]!;

    expect(day.usage!.map((r) => r.ws)).toEqual(["big", "small"]);
    expect(day.machine!.stats.samples).toBe(10);
  });

  test("without a usage source the rows are empty", () => {
    const views = computeViews(fileStore(mkdtempSync(join(tmpdir(), "perf-usage-empty-"))), 10 * MIN, {});

    expect(Object.values(views)[0]!.usage).toEqual([]);
    expect(Object.values(views)[0]!.machine).toBeUndefined();
  });
});

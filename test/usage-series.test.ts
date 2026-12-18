import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileStore } from "../src/history";
import type { MachineRaw } from "../src/machine-load";
import { GroupKind, type UsageGroup, type UsageSnapshot } from "../src/proc-usage";
import { type RecordDeps, recordUsage } from "../src/usage-record";
import {
  baselineFor,
  bucketSeries,
  foldLimit,
  foldMachine,
  foldUsage,
  LIMITS_KEY,
  type LimitSampleRecord,
  limitRecord,
  MACHINE_KEY,
  type MachineSampleRecord,
  machineRecord,
  pressured,
  recordDue,
  statOf,
  type UsageSampleRecord,
  workspaceRecords,
} from "../src/usage-series";

const MIN = 60_000;
const GAP = 150_000;

const u = (at: number, rssKb: number, cpu = 0, procs = 1): UsageSampleRecord => ({ kind: "usage-sample", at, rssKb, cpu, procs });

const m = (at: number, over: Partial<MachineSampleRecord> = {}): MachineSampleRecord => ({ kind: "machine-sample", at, memUsedPercent: 50, memAvailKb: 1000, memTotalKb: 2000, swapUsedPercent: 0, ...over });

const rawAt = (at: number, busy: number): MachineRaw => ({ at, cpu: { busy, total: busy * 2 }, memTotalKb: 1000, memAvailKb: 500, swapTotalKb: 0, swapFreeKb: 0 });

const group = (name: string, kind: UsageGroup["kind"], rssKb: number, cpuPercent: number): UsageGroup => ({ name, kind, rssKb, cpuPercent, procs: 2, roots: [], subagents: [] });

describe("statOf", () => {
  test("weights by time", () => {
    const s = statOf([{ v: 10, w: 90 }, { v: 100, w: 10 }])!;

    expect(s.avg).toBeCloseTo(19);
    expect(s.max).toBe(100);
    expect(s.p95).toBe(100);
  });

  test("p95 ignores a spike under 5% of the time", () => {
    expect(statOf([{ v: 10, w: 97 }, { v: 100, w: 3 }])!.p95).toBe(10);
  });

  test("one instant weighs its points alike", () => {
    expect(statOf([{ v: 2, w: 0 }, { v: 4, w: 0 }])!.avg).toBe(3);
  });

  test("nothing in, nothing out", () => {
    expect(statOf([])).toBeUndefined();
  });
});

describe("foldUsage", () => {
  test("time-weighted memory over a steady series", () => {
    const rows = [u(0, 1000, 10), u(MIN, 1000, 10), u(2 * MIN, 4000, 40)];
    const s = foldUsage(rows, 0, 3 * MIN, GAP)!;

    expect(s.samples).toBe(3);
    expect(s.coveredMs).toBe(3 * MIN);
    expect(s.memKb.avg).toBeCloseTo(2000);
    expect(s.memKb.max).toBe(4000);
    expect(s.cpu.max).toBe(40);
    expect(s.last.rssKb).toBe(4000);
  });

  test("a gap is not filled in", () => {
    // server down for an hour between the two samples: the first counts for GAP only, so the average is not dragged to it
    const rows = [u(0, 1000), u(60 * MIN, 5000)];
    const s = foldUsage(rows, 0, 61 * MIN, GAP)!;

    expect(s.coveredMs).toBe(GAP + MIN);
    expect(s.memKb.avg).toBeCloseTo((1000 * GAP + 5000 * MIN) / (GAP + MIN));
  });

  test("samples outside the window are left out", () => {
    const s = foldUsage([u(0, 9000), u(10 * MIN, 1000), u(11 * MIN, 3000)], 5 * MIN, 12 * MIN, GAP)!;

    expect(s.samples).toBe(2);
    expect(s.memKb.max).toBe(3000);
  });

  test("an unsorted series folds the same", () => {
    const a = [u(0, 1000), u(MIN, 3000)];

    expect(foldUsage([...a].reverse(), 0, 2 * MIN, GAP)).toEqual(foldUsage(a, 0, 2 * MIN, GAP));
  });

  test("no samples is undefined", () => {
    expect(foldUsage([], 0, MIN, GAP)).toBeUndefined();
  });
});

describe("foldMachine", () => {
  test("time under pressure counts only covered time", () => {
    const rows = [m(0), m(MIN, { psiMemory: 30 }), m(2 * MIN, { psiMemory: 0 })];
    const s = foldMachine(rows, 0, 3 * MIN, GAP)!;

    expect(s.pressureMs).toBe(MIN);
    expect(s.coveredMs).toBe(3 * MIN);
  });

  test("no pressure time across a gap", () => {
    const rows = [m(0, { psiMemory: 30 }), m(60 * MIN, { psiMemory: 30 })];

    expect(foldMachine(rows, 0, 61 * MIN, GAP)!.pressureMs).toBe(GAP + MIN);
  });

  test("cpu and load are skipped where unset", () => {
    const s = foldMachine([m(0), m(MIN, { cpu: 50, load1: 2 })], 0, 2 * MIN, GAP)!;

    expect(s.cpu!.avg).toBe(50);
    expect(s.load1!.max).toBe(2);
    expect(foldMachine([m(0)], 0, MIN, GAP)!.cpu).toBeUndefined();
  });

  test("lowest available memory", () => {
    expect(foldMachine([m(0, { memAvailKb: 500 }), m(MIN, { memAvailKb: 900 })], 0, 2 * MIN, GAP)!.memAvailMinKb).toBe(500);
  });

  test("without PSI, nearly full memory is pressure", () => {
    expect(pressured(m(0, { memUsedPercent: 95 }))).toBe(true);
    expect(pressured(m(0, { memUsedPercent: 50 }))).toBe(false);
    expect(pressured(m(0, { memUsedPercent: 95, psiMemory: 1 }))).toBe(false);
  });
});

describe("recordDue", () => {
  test("first, interval passed, a pass that lands early, a clock gone back", () => {
    expect(recordDue(undefined, 5, MIN, 10_000)).toBe(true);
    expect(recordDue(0, MIN, MIN, 10_000)).toBe(true);
    expect(recordDue(0, MIN - 4_000, MIN, 10_000)).toBe(true);
    expect(recordDue(0, MIN - 6_000, MIN, 10_000)).toBe(false);
    expect(recordDue(100, 50, MIN, 10_000)).toBe(true);
  });
});

describe("records", () => {
  test("a snapshot gives workspace and orchestration groups only", () => {
    const snap: UsageSnapshot = {
      at: 7,
      cpuSeconds: {},
      groups: [group("ws1", GroupKind.Workspace, 500, 12.34), group("@root", GroupKind.Orchestration, 100, 1), group("server", GroupKind.Server, 1, 1), group("old", GroupKind.Gone, 1, 1)],
    };

    expect([...workspaceRecords(snap).keys()]).toEqual(["ws1", "@root"]);
    expect(workspaceRecords(snap).get("ws1")).toEqual({ kind: "usage-sample", at: 7, rssKb: 500, cpu: 12.3, procs: 2 });
  });

  test("a machine record keeps only what is set", () => {
    const r = machineRecord({ at: 1, memUsedPercent: 40.04, memAvailKb: 10.4, memTotalKb: 20, swapUsedPercent: 0 });

    expect(r).toEqual({ kind: "machine-sample", at: 1, memUsedPercent: 40, memAvailKb: 10, memTotalKb: 20, swapUsedPercent: 0 });
    expect(machineRecord({ at: 1, cpuPercent: 33.33, memUsedPercent: 1, memAvailKb: 1, memTotalKb: 1, swapUsedPercent: 0, psi: { cpu: 1, memory: 2, memoryFull: 0, io: 3 } }, 1.234)).toMatchObject({ cpu: 33.3, load1: 1.23, psiMemory: 2, psiCpu: 1, psiIo: 3 });
  });

  test("a baseline older than the gap is dropped", () => {
    const raw = rawAt(0, 0);

    expect(baselineFor(raw, MIN, MIN)).toBe(raw);
    expect(baselineFor(raw, 10 * MIN, MIN)).toBeUndefined();
    expect(baselineFor(undefined, MIN, MIN)).toBeUndefined();
  });
});

describe("bucketSeries", () => {
  test("means per bucket, undefined where empty", () => {
    const rows = [u(0, 10), u(5, 30), u(95, 50)];

    expect(bucketSeries(rows, (r) => r.rssKb, 0, 100, 4)).toEqual([20, undefined, undefined, 50]);
  });
});

describe("bucketSeries edge", () => {
  test("a sample at the window's end lands in the last bucket", () => {
    expect(bucketSeries([{ at: 100, v: 7 }], (r) => r.v, 0, 100, 4)).toEqual([undefined, undefined, undefined, 7]);
  });

  test("an empty window has no values and no NaN slot", () => {
    expect(bucketSeries([{ at: 5, v: 7 }], (r) => r.v, 5, 5, 3)).toEqual([undefined, undefined, undefined]);
  });
});

describe("pressured thresholds", () => {
  const base = { kind: "machine-sample" as const, at: 0, memUsedPercent: 10, memAvailKb: 1, memTotalKb: 2, swapUsedPercent: 0 };

  test.each([
    ["psiMemory", 10],
    ["psiCpu", 50],
    ["psiIo", 50],
  ] as const)("%s at its limit is pressure, below it is not", (key, limit) => {
    const calm = { ...base, psiMemory: 0, psiCpu: 0, psiIo: 0 };

    expect(pressured({ ...calm, [key]: limit })).toBe(true);
    expect(pressured({ ...calm, [key]: limit - 1 })).toBe(false);
  });
});

describe("recordUsage", () => {
  const dir = mkdtempSync(join(tmpdir(), "usage-record-"));

  const snap = (at: number): UsageSnapshot => ({ at, cpuSeconds: {}, groups: [group("ws1", GroupKind.Workspace, 100, 5)] });

  test("writes one line per workspace and the machine each interval, and no more between", () => {
    const store = fileStore(join(dir, "series"));
    const deps: RecordDeps = { store, stateFile: join(dir, "state.json"), intervalMs: MIN, readMachine: (at) => rawAt(at, at / 1000), load1: () => 0.5, limits: () => undefined };

    expect(recordUsage(snap(1_000), deps)).toBe(true);
    expect(recordUsage(snap(11_000), deps)).toBe(false);
    expect(recordUsage(snap(61_000), deps)).toBe(true);

    expect(store.read("ws1")).toHaveLength(2);
    const machine = store.read(MACHINE_KEY).filter((r) => r.kind === "machine-sample");

    expect(machine).toHaveLength(2);
    expect(machine[0]!.cpu).toBeUndefined();
    expect(machine[1]!.cpu).toBeCloseTo(50);
    expect(machine[1]!.load1).toBe(0.5);
    rmSync(dir, { recursive: true, force: true });
  });
});

const HOUR = 3_600_000;
const lim = (at: number, pct: number, resetsAt: number, weekly?: { pct: number; resetsAt: number }): LimitSampleRecord => ({ kind: "limit-sample", at, fiveHour: { pct, resetsAt }, ...(weekly && { weekly }) });

describe("limitRecord", () => {
  const now = 10 * HOUR;
  const open = { pct: 41.26, resetsAt: 12 * 3600 };

  test("keeps open windows stamped with the statusline's time", () => {
    expect(limitRecord({ at: now - MIN, fiveHour: open, weekly: { pct: 5, resetsAt: 9 * 3600 } }, now, 5 * MIN)).toEqual({ kind: "limit-sample", at: now - MIN, fiveHour: { pct: 41.3, resetsAt: 12 * 3600 } });
  });

  test("none when missing, stale, from the future or with every window over", () => {
    expect(limitRecord(undefined, now, 5 * MIN)).toBeUndefined();
    expect(limitRecord({ at: now - 6 * MIN, fiveHour: open }, now, 5 * MIN)).toBeUndefined();
    expect(limitRecord({ at: now + MIN, fiveHour: open }, now, 5 * MIN)).toBeUndefined();
    expect(limitRecord({ at: 0, fiveHour: open }, now, 5 * MIN)).toBeUndefined();
    expect(limitRecord({ at: now - MIN, fiveHour: { pct: 90, resetsAt: 9 * 3600 } }, now, 5 * MIN)).toBeUndefined();
  });
});

describe("foldLimit", () => {
  // a window that resets at 5h, so 2.5h in at the newest sample
  const reset = 5 * 3600;
  const rows = [lim(0, 10, reset), lim(HOUR, 20, reset), lim(2.5 * HOUR, 50, reset)];

  test("time-weighted average, peak and the burn over the elapsed window", () => {
    const s = foldLimit(rows, "fiveHour", 0, 2.5 * HOUR, { maxGapMs: 2 * HOUR })!;

    expect(s.samples).toBe(3);
    expect(s.pct.max).toBe(50);
    expect(s.pct.avg).toBeCloseTo((10 * 1 + 20 * 1.5) / 2.5);
    expect(s.last).toEqual({ at: 2.5 * HOUR, pct: 50, resetsAt: reset });
    expect(s.burnPerHour).toBe(20);
    expect(s.hoursToLimit).toBe(2.5);
    expect(s.projectedPct).toBe(100);
    expect(s.hitsLimit).toBe(false);
    expect(s.windows).toBe(1);
  });

  test("a burn that reaches the limit before the reset is flagged", () => {
    const s = foldLimit([lim(0, 10, reset), lim(2 * HOUR, 70, reset)], "fiveHour", 0, 2 * HOUR, { maxGapMs: 3 * HOUR })!;

    expect(s.burnPerHour).toBe(35);
    expect(s.hoursToLimit).toBe(0.86);
    expect(s.projectedPct).toBe(175);
    expect(s.hitsLimit).toBe(true);
  });

  test("no burn in the first tenth of a window, none at 100 percent is still the limit", () => {
    const early = foldLimit([lim(0, 5, reset)], "fiveHour", 0, MIN, { maxGapMs: GAP })!;

    expect(early.burnPerHour).toBeUndefined();
    expect(early.hoursToLimit).toBeUndefined();
    expect(early.hitsLimit).toBe(false);

    const full = foldLimit([lim(0, 100, reset)], "fiveHour", 0, MIN, { maxGapMs: GAP })!;

    expect(full.hoursToLimit).toBe(0);
    expect(full.hitsLimit).toBe(true);
  });

  test("counts the windows seen and ignores a window the sample lacks", () => {
    const two = [lim(0, 90, 3600), lim(2 * HOUR, 5, 3600 * 7)];

    expect(foldLimit(two, "fiveHour", 0, 3 * HOUR, { maxGapMs: 5 * HOUR })!.windows).toBe(2);
    expect(foldLimit(two, "weekly", 0, 3 * HOUR, { maxGapMs: 5 * HOUR })).toBeUndefined();
    expect(foldLimit(rows, "fiveHour", 4 * HOUR, 5 * HOUR, { maxGapMs: HOUR })).toBeUndefined();
  });
});

describe("foldLimit weekly and closed windows", () => {
  const week = 7 * 86400;

  test("the weekly window burns against its own length", () => {
    // 3.5 days in, 35% used: 10% a day, 100% a week out
    const s = foldLimit([{ kind: "limit-sample", at: 3.5 * 24 * HOUR, weekly: { pct: 35, resetsAt: week } }], "weekly", 0, 3.5 * 24 * HOUR, { maxGapMs: HOUR })!;

    expect(s.burnPerHour).toBe(0.42);
    expect(s.projectedPct).toBe(70);
    expect(s.hitsLimit).toBe(false);
  });

  test("a window that closed before the end of the range has no burn or projection", () => {
    const s = foldLimit([lim(0, 85, 4 * 3600), lim(3 * HOUR, 85, 4 * 3600)], "fiveHour", 0, 2 * 86_400_000, { maxGapMs: 4 * HOUR })!;

    expect(s.burnPerHour).toBeUndefined();
    expect(s.hoursToLimit).toBeUndefined();
    expect(s.projectedPct).toBeUndefined();
    expect(s.hitsLimit).toBe(false);
  });
});

describe("recordUsage limits", () => {
  test("records the limits once per statusline write, never stale ones, and keeps the series apart", () => {
    const dir = mkdtempSync(join(tmpdir(), "usage-limits-"));
    const store = fileStore(join(dir, "series"));
    let limits: Parameters<typeof limitRecord>[0];
    const deps: RecordDeps = { store, stateFile: join(dir, "state.json"), intervalMs: MIN, readMachine: (at) => rawAt(at, at / 1000), load1: () => undefined, limits: () => limits };
    const snap = (at: number): UsageSnapshot => ({ at, cpuSeconds: {}, groups: [] });
    const reset = 1_000_000;

    recordUsage(snap(61_000), deps);
    expect(store.read(LIMITS_KEY)).toHaveLength(0);

    limits = { at: 60_000, fiveHour: { pct: 10, resetsAt: reset } };
    recordUsage(snap(121_000), deps);
    recordUsage(snap(181_000), deps);
    expect(store.read(LIMITS_KEY)).toEqual([{ kind: "limit-sample", at: 60_000, fiveHour: { pct: 10, resetsAt: reset } }]);

    limits = { at: 170_000, fiveHour: { pct: 12, resetsAt: reset } };
    recordUsage(snap(241_000), deps);
    expect(store.read(LIMITS_KEY)).toHaveLength(2);

    limits = { at: 250_000, fiveHour: { pct: 13, resetsAt: reset } };
    recordUsage(snap(1_000_000), deps);
    expect(store.read(LIMITS_KEY)).toHaveLength(2);
    rmSync(dir, { recursive: true, force: true });
  });
});

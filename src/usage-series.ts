import type { MachineRaw, MachineSample } from "./machine-load";
import type { UsageSnapshot } from "./proc-usage";
import { GroupKind } from "./proc-usage";
import { FIVE_HOUR_SECS, WEEK_SECS } from "./limits";
import { windowProgress, type WorkingHours } from "./working-hours";

/**
 * The resource-usage series: one sample per workspace and one for the machine every `perf.usage-interval-seconds`, kept in
 * `<meta>/usage-history` (not the workspace history, so a month of samples never pushes out its turns). Pure: the recorder
 * (`src/usage-record.ts`) does the I/O, and the folds here are time-weighted and never invent a sample across a gap.
 */

/** One workspace's (or orchestration tab's) processes at one moment. */
export interface UsageSampleRecord {
  kind: "usage-sample";
  at: number;
  /** Resident memory of every process of the group, kB (shared pages count once per process). */
  rssKb: number;
  /** CPU share over the pass's last interval, percent of one core. */
  cpu: number;
  procs: number;
}

/** The whole machine at one moment. */
export interface MachineSampleRecord {
  kind: "machine-sample";
  at: number;
  /** Busy share of every core since the last record, percent; unset on a first sample or after a gap. */
  cpu?: number;
  /** One-minute load average. */
  load1?: number;
  memUsedPercent: number;
  memAvailKb: number;
  memTotalKb: number;
  swapUsedPercent: number;
  /** PSI avg10 "some" for memory, CPU and IO, percent (Linux). */
  psiMemory?: number;
  psiCpu?: number;
  psiIo?: number;
}

/** One usage-limit window as Claude's statusline reported it. */
export interface LimitPoint {
  /** Percent of the window's limit used. */
  pct: number;
  /** When the window resets, epoch seconds. */
  resetsAt: number;
}

/** Claude's usage limits at one moment (`src/limits.ts`): the session (five-hour) and weekly windows. A window that was unknown or already over is absent. */
export interface LimitSampleRecord {
  kind: "limit-sample";
  /** When the statusline wrote the limits, ms. */
  at: number;
  fiveHour?: LimitPoint;
  weekly?: LimitPoint;
}

export type SeriesRecord = UsageSampleRecord | MachineSampleRecord | LimitSampleRecord;

/** The store key of the limits series. */
export const LIMITS_KEY = "@limits";

export type LimitWindow = "fiveHour" | "weekly";

export const LIMIT_WINDOWS: readonly LimitWindow[] = ["fiveHour", "weekly"];

export const LIMIT_WINDOW_SECS: Record<LimitWindow, number> = { fiveHour: FIVE_HOUR_SECS, weekly: WEEK_SECS };

export const hoursFor = (which: LimitWindow, hours: WorkingHours | undefined): WorkingHours | undefined => (which === "weekly" ? hours : undefined);

/** The store key of the machine's series. */
export const MACHINE_KEY = "@machine";

/** A sample covers at most this many sample intervals; the time past it is a gap (the server was down). */
export const GAP_INTERVALS = 2.5;

/** Whether a record is due: none yet, or a full interval has passed (less half a pass, so a pass that lands early still records). */
export function recordDue(lastAt: number | undefined, now: number, intervalMs: number, passMs: number): boolean {
  return lastAt === undefined || now < lastAt || now - lastAt >= intervalMs - passMs / 2;
}

/** The records of a snapshot: one per workspace or orchestration group that has processes. */
export function workspaceRecords(snapshot: UsageSnapshot): Map<string, UsageSampleRecord> {
  return new Map(
    snapshot.groups
      .filter((g) => g.kind === GroupKind.Workspace || g.kind === GroupKind.Orchestration)
      .map((g) => [g.name, { kind: "usage-sample" as const, at: snapshot.at, rssKb: g.rssKb, cpu: round(g.cpuPercent), procs: g.procs }]),
  );
}

const round = (n: number, places = 1) => Math.round(n * 10 ** places) / 10 ** places;

/** The machine's record from a sample (`sampleOf`); `load1` from `os.loadavg`. */
export function machineRecord(sample: MachineSample, load1?: number): MachineSampleRecord {
  const rec: MachineSampleRecord = {
    kind: "machine-sample",
    at: sample.at,
    memUsedPercent: round(sample.memUsedPercent),
    memAvailKb: Math.round(sample.memAvailKb),
    memTotalKb: Math.round(sample.memTotalKb),
    swapUsedPercent: round(sample.swapUsedPercent),
  };

  if (sample.cpuPercent !== undefined) rec.cpu = round(sample.cpuPercent);

  if (load1 !== undefined) rec.load1 = round(load1, 2);

  if (sample.psi) {
    rec.psiMemory = round(sample.psi.memory);
    rec.psiCpu = round(sample.psi.cpu);
    rec.psiIo = round(sample.psi.io);
  }

  return rec;
}

/**
 * The record for the limits the statusline last wrote: none when they are missing, older than `maxAgeMs` (no session was running)
 * or hold no window still open. Stamped with the statusline's own time, so a sample is never newer than what it saw.
 */
export function limitRecord(limits: { at: number; fiveHour?: LimitPoint | undefined; weekly?: LimitPoint | undefined } | undefined, now: number, maxAgeMs: number): LimitSampleRecord | undefined {
  if (!limits || !(limits.at > 0) || limits.at > now || now - limits.at > maxAgeMs) return undefined;

  const open = (p: LimitPoint | undefined): LimitPoint | undefined => (p && p.resetsAt * 1000 > limits.at ? { pct: round(p.pct), resetsAt: Math.round(p.resetsAt) } : undefined);
  const fiveHour = open(limits.fiveHour);
  const weekly = open(limits.weekly);

  if (!fiveHour && !weekly) return undefined;

  return { kind: "limit-sample", at: limits.at, ...(fiveHour && { fiveHour }), ...(weekly && { weekly }) };
}

/** The CPU baseline for the next record: kept only while it is recent enough to average over. */
export const baselineFor = (before: MachineRaw | undefined, now: number, intervalMs: number): MachineRaw | undefined =>
  before && now > before.at && now - before.at <= intervalMs * GAP_INTERVALS ? before : undefined;

/** Average, 95th percentile and maximum of one measure. */
export interface Stat {
  avg: number;
  p95: number;
  max: number;
}

/** A measure and the time it held, ms. */
interface Weighted {
  v: number;
  w: number;
}

/** A sample's weight is the time until the next one (or the window's end), capped so a gap is not filled in. */
function weigh<T extends { at: number }>(rows: readonly T[], value: (r: T) => number | undefined, to: number, maxGapMs: number): Weighted[] {
  return rows.flatMap((r, i) => {
    const v = value(r);

    if (v === undefined) return [];

    const next = rows[i + 1]?.at ?? to;

    return [{ v, w: Math.max(0, Math.min(next - r.at, maxGapMs)) }];
  });
}

/** Time-weighted stat of the points; undefined with no point. A single instant (every weight 0) weighs its points alike. */
export function statOf(points: readonly Weighted[]): Stat | undefined {
  if (!points.length) return undefined;

  const total = points.reduce((t, p) => t + p.w, 0);
  const pts = total > 0 ? points.filter((p) => p.w > 0) : points.map((p) => ({ v: p.v, w: 1 }));
  const sum = total > 0 ? total : pts.length;
  const sorted = pts.toSorted((a, b) => a.v - b.v);
  let seen = 0;
  let p95 = sorted[sorted.length - 1]!.v;

  for (const p of sorted) {
    seen += p.w;

    if (seen >= sum * 0.95 - 1e-9) {
      p95 = p.v;
      break;
    }
  }

  return { avg: pts.reduce((t, p) => t + p.v * p.w, 0) / sum, p95, max: Math.max(...points.map((p) => p.v)) };
}

const inWindow = <T extends { at: number }>(rows: readonly T[], from: number, to: number) => rows.filter((r) => r.at >= from && r.at <= to).toSorted((a, b) => a.at - b.at);

/** One workspace's usage over a window. */
export interface UsageStats {
  samples: number;
  /** Time the samples cover (never across a gap). */
  coveredMs: number;
  memKb: Stat;
  cpu: Stat;
  procsMax: number;
  /** The newest sample in the window. */
  last: UsageSampleRecord;
}

/** Fold a workspace's samples in [from, to]; undefined when it has none. */
export function foldUsage(records: readonly UsageSampleRecord[], from: number, to: number, maxGapMs: number): UsageStats | undefined {
  const rows = inWindow(records, from, to);
  const last = rows[rows.length - 1];

  if (!last) return undefined;

  const mem = weigh(rows, (r) => r.rssKb, to, maxGapMs);

  return {
    samples: rows.length,
    coveredMs: mem.reduce((t, p) => t + p.w, 0),
    memKb: statOf(mem)!,
    cpu: statOf(weigh(rows, (r) => r.cpu, to, maxGapMs))!,
    procsMax: Math.max(...rows.map((r) => r.procs)),
    last,
  };
}

/** PSI some-percent at or above which a machine is counted as under pressure. */
export const PRESSURE_PSI = { memory: 10, cpu: 50, io: 50 } as const;

/** Memory in use at which a machine with no PSI (macOS) is counted as under pressure. */
export const PRESSURE_MEM_PERCENT = 90;

/** Whether one machine sample is under pressure: a stall measure over its limit, or without PSI, memory nearly full. */
export function pressured(r: MachineSampleRecord): boolean {
  if (r.psiMemory === undefined) return r.memUsedPercent >= PRESSURE_MEM_PERCENT;

  return r.psiMemory >= PRESSURE_PSI.memory || (r.psiCpu ?? 0) >= PRESSURE_PSI.cpu || (r.psiIo ?? 0) >= PRESSURE_PSI.io;
}

/** The machine over a window. */
export interface MachineStats {
  samples: number;
  coveredMs: number;
  /** Time under pressure, ms of covered time. */
  pressureMs: number;
  cpu?: Stat;
  load1?: Stat;
  memUsedPercent: Stat;
  swapUsedPercent: Stat;
  /** The lowest available memory seen, kB. */
  memAvailMinKb: number;
  last: MachineSampleRecord;
}

/** Fold the machine's samples in [from, to]; undefined when there are none. */
export function foldMachine(records: readonly MachineSampleRecord[], from: number, to: number, maxGapMs: number): MachineStats | undefined {
  const rows = inWindow(records, from, to);
  const last = rows[rows.length - 1];

  if (!last) return undefined;

  const mem = weigh(rows, (r) => r.memUsedPercent, to, maxGapMs);
  const pressurePoints = weigh(rows, (r) => (pressured(r) ? 1 : 0), to, maxGapMs);

  return {
    samples: rows.length,
    coveredMs: mem.reduce((t, p) => t + p.w, 0),
    pressureMs: pressurePoints.reduce((t, p) => t + p.v * p.w, 0),
    cpu: statOf(weigh(rows, (r) => r.cpu, to, maxGapMs)),
    load1: statOf(weigh(rows, (r) => r.load1, to, maxGapMs)),
    memUsedPercent: statOf(mem)!,
    swapUsedPercent: statOf(weigh(rows, (r) => r.swapUsedPercent, to, maxGapMs))!,
    memAvailMinKb: Math.min(...rows.map((r) => r.memAvailKb)),
    last,
  };
}

/** The window cut into `buckets` equal parts, each the mean of the samples in it (undefined where no sample lies): the series a sparkline draws. */
export function bucketSeries<T extends { at: number }>(rows: readonly T[], value: (r: T) => number | undefined, from: number, to: number, buckets: number): (number | undefined)[] {
  const size = (to - from) / buckets;

  if (!(size > 0)) return Array.from({ length: buckets }, () => undefined);

  const sums = Array.from({ length: buckets }, () => ({ t: 0, n: 0 }));

  for (const r of rows) {
    const v = value(r);

    if (v === undefined || r.at < from || r.at > to) continue;

    const slot = sums[Math.min(buckets - 1, Math.floor((r.at - from) / size))]!;
    slot.t += v;
    slot.n += 1;
  }

  return sums.map((s) => (s.n ? s.t / s.n : undefined));
}

/** One limit window over a time window. */
export interface LimitStats {
  samples: number;
  coveredMs: number;
  /** Percent of the limit used: time-weighted average, 95th percentile and the peak (max). */
  pct: Stat;
  /** The newest sample's reading. */
  last: { at: number; pct: number; resetsAt: number };
  /** Distinct windows (resets) the samples span. */
  windows: number;
  /** Percent of the limit per hour, averaged over the elapsed part of the newest window; unset in its first tenth, where it is noise. */
  burnPerHour?: number;
  /** Hours from the newest sample until the limit is reached at that burn (0 when already there); unset with no burn. */
  hoursToLimit?: number;
  /** Percent used at the reset if the burn holds. */
  projectedPct?: number;
  /** The limit would be reached before the window resets. */
  hitsLimit: boolean;
}

/** Fold one window of the limits samples in [from, to]; undefined when none carries it. */
export function foldLimit(records: readonly LimitSampleRecord[], which: LimitWindow, from: number, to: number, maxGapMs: number, workingHours?: WorkingHours): LimitStats | undefined {
  const rows = inWindow(records.filter((r) => r[which] !== undefined), from, to);
  const lastRow = rows[rows.length - 1];

  if (!lastRow) return undefined;

  const p = lastRow[which]!;
  const pts = weigh(rows, (r) => r[which]!.pct, to, maxGapMs);
  const windowSecs = LIMIT_WINDOW_SECS[which];
  const { elapsedSecs, leftSecs } = windowProgress(p.resetsAt, windowSecs, lastRow.at / 1000, hoursFor(which, workingHours));
  const totalSecs = elapsedSecs + leftSecs;

  const stats: LimitStats = {
    samples: rows.length,
    coveredMs: pts.reduce((t, x) => t + x.w, 0),
    pct: statOf(pts)!,
    last: { at: lastRow.at, pct: p.pct, resetsAt: p.resetsAt },
    windows: new Set(rows.map((r) => Math.round(r[which]!.resetsAt / 60))).size,
    hitsLimit: p.pct >= 100,
  };

  // a window that closed before the end of the range says nothing about burn or time to the limit
  const open = p.resetsAt * 1000 > to;

  if (p.pct >= 100 && open) stats.hoursToLimit = 0;

  if (open && leftSecs > 0 && elapsedSecs > 0 && elapsedSecs * 10 >= totalSecs) {
    const burn = p.pct / (elapsedSecs / 3600);

    stats.burnPerHour = round(burn, 2);
    stats.projectedPct = round(p.pct + (burn * leftSecs) / 3600);

    if (burn > 0 && p.pct < 100) {
      stats.hoursToLimit = round((100 - p.pct) / burn, 2);
      stats.hitsLimit = stats.hoursToLimit * 3600 < leftSecs;
    }
  }

  return stats;
}

